//! Reads Claude Code session logs (~/.claude/projects/**/*.jsonl) and
//! aggregates token usage.
//!
//! Two quirks of the log format matter:
//! - One API response is written as several lines (one per content block),
//!   all sharing `message.id` + `requestId`, so records must be de-duplicated.
//! - Older Claude Code versions wrote the first of those lines mid-stream, with
//!   a partial `output_tokens`. Keeping the max of each field gives the final
//!   numbers (matches ccusage exactly).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::pricing;

#[derive(Clone, Debug)]
pub struct Record {
    pub ts: DateTime<Local>,
    pub model: String,
    pub project: String,
    pub fast: bool,
    pub input: u64,
    pub output: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
}

impl Record {
    fn merge_max(&mut self, other: &Record) {
        // `speed` is only written on the final line of a message.
        self.fast |= other.fast;
        self.input = self.input.max(other.input);
        self.output = self.output.max(other.output);
        self.cache_write_5m = self.cache_write_5m.max(other.cache_write_5m);
        self.cache_write_1h = self.cache_write_1h.max(other.cache_write_1h);
        self.cache_read = self.cache_read.max(other.cache_read);
    }

    fn cost(&self) -> f64 {
        pricing::cost(
            &self.model,
            self.fast,
            self.input,
            self.output,
            self.cache_write_5m,
            self.cache_write_1h,
            self.cache_read,
        )
    }
}

// --- log line shape (only the fields we need) ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    request_id: Option<String>,
    timestamp: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct CwdOnly {
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    cache_creation: Option<CacheCreation>,
    speed: Option<String>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default)]
    ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    ephemeral_1h_input_tokens: u64,
}

fn parse_line(line: &str, project: &str) -> Option<(String, Record)> {
    if !line.contains("\"usage\"") {
        return None;
    }
    let l: Line = serde_json::from_str(line).ok()?;
    if l.kind.as_deref() != Some("assistant") {
        return None;
    }
    let msg = l.message?;
    let usage = msg.usage?;
    let model = msg.model.unwrap_or_default();
    if model.starts_with('<') {
        return None; // "<synthetic>" placeholder messages
    }
    let key = format!("{}:{}", msg.id?, l.request_id?);
    let ts = DateTime::parse_from_rfc3339(l.timestamp.as_deref()?)
        .ok()?
        .with_timezone(&Local);

    let (cache_write_5m, cache_write_1h) = match usage.cache_creation {
        Some(c) if c.ephemeral_5m_input_tokens + c.ephemeral_1h_input_tokens > 0 => {
            (c.ephemeral_5m_input_tokens, c.ephemeral_1h_input_tokens)
        }
        _ => (usage.cache_creation_input_tokens, 0),
    };

    Some((
        key,
        Record {
            ts,
            model,
            project: project.to_string(),
            fast: usage.speed.as_deref() == Some("fast"),
            input: usage.input_tokens,
            output: usage.output_tokens,
            cache_write_5m,
            cache_write_1h,
            cache_read: usage.cache_read_input_tokens,
        },
    ))
}

// --- incremental scanner ---

pub struct Scanner {
    root: PathBuf,
    /// Bytes already consumed per file (always at a line boundary).
    offsets: HashMap<PathBuf, u64>,
    /// Project per file: the folder the session started in (first cwd seen).
    /// Per-message cwd changes when Claude cd-s into subfolders.
    file_project: HashMap<PathBuf, String>,
    records: HashMap<String, Record>,
    pub loaded: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner {
    pub fn new() -> Self {
        let root = dirs::home_dir()
            .unwrap_or_default()
            .join(".claude")
            .join("projects");
        Self::with_root(root)
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self {
            root,
            offsets: HashMap::new(),
            file_project: HashMap::new(),
            records: HashMap::new(),
            loaded: false,
        }
    }

    /// Reads any new lines appended since the last call. Returns true if
    /// anything changed.
    pub fn refresh(&mut self) -> bool {
        let mut files = Vec::new();
        collect_jsonl(&self.root, &mut files);
        // The first scan always counts as a change, even with no logs yet,
        // so the UI leaves its loading state.
        let mut changed = !self.loaded;
        for (path, len) in files {
            let offset = self.offsets.get(&path).copied().unwrap_or(0);
            if len == offset {
                continue;
            }
            // File shrank (rewritten): read it again from the start.
            let start = if len < offset { 0 } else { offset };
            match self.read_from(&path, start) {
                Ok(consumed) => {
                    self.offsets.insert(path, start + consumed);
                    changed = true;
                }
                Err(_) => continue, // locked or vanished; try next tick
            }
        }
        self.loaded = true;
        changed
    }

    /// Streams complete lines from `start`; returns the bytes consumed.
    fn read_from(&mut self, path: &Path, start: u64) -> std::io::Result<u64> {
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(start))?;
        let mut reader = BufReader::with_capacity(1 << 16, f);
        let fallback_project = project_from_path(&self.root, path);
        let mut consumed = 0u64;
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = reader.read_until(b'\n', &mut buf)?;
            // Only consume complete lines; a partially written last line is
            // picked up on the next refresh.
            if n == 0 || buf.last() != Some(&b'\n') {
                break;
            }
            consumed += n as u64;
            let Ok(line) = std::str::from_utf8(&buf[..n - 1]) else {
                continue;
            };
            if !self.file_project.contains_key(path) && line.contains("\"cwd\"") {
                let cwd = serde_json::from_str::<CwdOnly>(line).ok().and_then(|l| l.cwd);
                if let Some(name) = cwd.as_deref().and_then(|c| Path::new(c).file_name()) {
                    self.file_project
                        .insert(path.to_path_buf(), name.to_string_lossy().into_owned());
                }
            }
            let project = self.file_project.get(path).unwrap_or(&fallback_project);
            if let Some((key, rec)) = parse_line(line, project) {
                self.records
                    .entry(key)
                    .and_modify(|r| r.merge_max(&rec))
                    .or_insert(rec);
            }
        }
        Ok(consumed)
    }

    pub fn summary(&self, range: Range) -> Summary {
        let now = Local::now();
        let today = now.date_naive();
        let from_day = match range {
            Range::Today => Some(today),
            Range::Week => Some(today - Duration::days(6)),
            Range::Month => Some(today - Duration::days(29)),
            Range::All => None,
        };
        let chart_from = today - Duration::days(29);
        let five_hours_ago = now - Duration::hours(5);

        let mut total = Totals::default();
        let mut last_5h = Totals::default();
        let mut today_totals = Totals::default();
        let mut by_model: HashMap<&str, Totals> = HashMap::new();
        let mut by_project: HashMap<&str, Totals> = HashMap::new();
        let mut by_day: HashMap<NaiveDate, Totals> = HashMap::new();

        for r in self.records.values() {
            let day = r.ts.date_naive();
            if day == today {
                today_totals.add(r);
            }
            if r.ts >= five_hours_ago {
                last_5h.add(r);
            }
            if day >= chart_from {
                by_day.entry(day).or_default().add(r);
            }
            if from_day.is_some_and(|d| day < d) {
                continue;
            }
            total.add(r);
            by_model.entry(&r.model).or_default().add(r);
            by_project.entry(&r.project).or_default().add(r);
        }

        let daily = (0..30)
            .map(|i| {
                let d = chart_from + Duration::days(i);
                Named {
                    name: d.format("%Y-%m-%d").to_string(),
                    totals: by_day.remove(&d).unwrap_or_default(),
                }
            })
            .collect();

        Summary {
            loaded: self.loaded,
            has_any: !self.records.is_empty(),
            updated_at: now.to_rfc3339(),
            total,
            today: today_totals,
            last_5h,
            by_model: sorted(by_model),
            by_project: sorted(by_project),
            daily,
        }
    }
}

fn sorted(map: HashMap<&str, Totals>) -> Vec<Named> {
    let mut v: Vec<Named> = map
        .into_iter()
        .map(|(name, totals)| Named {
            name: name.to_string(),
            totals,
        })
        .collect();
    v.sort_by_key(|n| std::cmp::Reverse(n.totals.tokens()));
    v
}

fn collect_jsonl(dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        // Query by path, not the directory entry: on NTFS the entry's size is
        // only updated when the writer closes the file.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            collect_jsonl(&path, out);
        } else if path.extension().is_some_and(|x| x == "jsonl") {
            out.push((path, meta.len()));
        }
    }
}

/// "C--Users-MSI-Desktop-Token" -> "Token" (used when a line has no cwd).
fn project_from_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .ok()
        .and_then(|p| p.components().next())
        .map(|c| {
            c.as_os_str()
                .to_string_lossy()
                .rsplit('-')
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .unwrap_or_default()
}

// --- output types ---

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Range {
    Today,
    Week,
    Month,
    All,
}

#[derive(Default, Serialize, Clone)]
pub struct Totals {
    pub messages: u64,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub cost: f64,
}

impl Totals {
    fn add(&mut self, r: &Record) {
        self.messages += 1;
        self.input += r.input;
        self.output += r.output;
        self.cache_write += r.cache_write_5m + r.cache_write_1h;
        self.cache_read += r.cache_read;
        self.cost += r.cost();
    }

    pub fn tokens(&self) -> u64 {
        self.input + self.output + self.cache_write + self.cache_read
    }
}

#[derive(Serialize)]
pub struct Named {
    pub name: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Serialize)]
pub struct Summary {
    pub loaded: bool,
    /// False when no session log has any usage at all (fresh install).
    pub has_any: bool,
    pub updated_at: String,
    pub total: Totals,
    pub today: Totals,
    pub last_5h: Totals,
    pub by_model: Vec<Named>,
    pub by_project: Vec<Named>,
    pub daily: Vec<Named>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn line(id: &str, req: &str, out: u64, ts: &str) -> String {
        format!(
            r#"{{"type":"assistant","requestId":"{req}","timestamp":"{ts}","cwd":"C:/proj/Demo","message":{{"id":"{id}","model":"claude-opus-5","usage":{{"input_tokens":10,"output_tokens":{out},"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"cache_creation":{{"ephemeral_5m_input_tokens":40,"ephemeral_1h_input_tokens":60}}}}}}}}"#
        )
    }

    fn scanner_with(lines: &[String]) -> (tempfile::TempDir, Scanner, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--proj-Demo");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("s1.jsonl");
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        let scanner = Scanner::with_root(dir.path().to_path_buf());
        (dir, scanner, file)
    }

    #[test]
    fn duplicate_lines_count_once_and_keep_the_final_output_count() {
        let now = Local::now().to_rfc3339();
        let (_dir, mut s, _) = scanner_with(&[
            line("m1", "r1", 5, &now),
            line("m1", "r1", 700, &now),
            line("m2", "r2", 20, &now),
        ]);
        assert!(s.refresh());
        let t = s.summary(Range::All).total;
        assert_eq!(t.messages, 2);
        assert_eq!(t.output, 720);
        assert_eq!(t.cache_write, 200);
        assert_eq!(t.cache_read, 2000);
        assert_eq!(s.summary(Range::All).by_project[0].name, "Demo");
    }

    #[test]
    fn refresh_reads_only_appended_complete_lines() {
        let now = Local::now().to_rfc3339();
        let (_dir, mut s, file) = scanner_with(&[line("m1", "r1", 5, &now)]);
        s.refresh();
        assert!(!s.refresh(), "nothing new");
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        // A partial line (no trailing newline) must wait for the next refresh.
        write!(f, "{}", line("m2", "r2", 9, &now)).unwrap();
        assert!(s.refresh());
        assert_eq!(s.summary(Range::All).total.messages, 1);
        writeln!(f).unwrap();
        assert!(s.refresh());
        assert_eq!(s.summary(Range::All).total.messages, 2);
    }

    #[test]
    fn ranges_filter_by_local_day() {
        let old = (Local::now() - Duration::days(10)).to_rfc3339();
        let now = Local::now().to_rfc3339();
        let (_dir, mut s, _) = scanner_with(&[line("m1", "r1", 5, &old), line("m2", "r2", 7, &now)]);
        s.refresh();
        assert_eq!(s.summary(Range::Today).total.messages, 1);
        assert_eq!(s.summary(Range::Week).total.messages, 1);
        assert_eq!(s.summary(Range::Month).total.messages, 2);
        assert_eq!(s.summary(Range::All).daily.len(), 30);
    }
}

#[cfg(test)]
mod fast_mode_tests {
    use super::*;

    #[test]
    fn fast_flag_from_the_final_line_wins() {
        let now = Local::now().to_rfc3339();
        let head = format!(
            r#"{{"type":"assistant","requestId":"r1","timestamp":"{now}","cwd":"C:/proj/Demo","message":{{"id":"m1","model":"claude-opus-5","usage":{{"input_tokens":10,"output_tokens":1}}}}}}"#
        );
        let tail = format!(
            r#"{{"type":"assistant","requestId":"r1","timestamp":"{now}","cwd":"C:/proj/Demo","message":{{"id":"m1","model":"claude-opus-5","usage":{{"input_tokens":10,"output_tokens":200,"speed":"fast"}}}}}}"#
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("s.jsonl"), format!("{head}\n{tail}\n")).unwrap();
        let mut s = Scanner::with_root(dir.path().to_path_buf());
        s.refresh();
        let t = s.summary(Range::All).total;
        assert_eq!(t.messages, 1);
        assert_eq!(t.output, 200);
        // Opus 5 fast mode: (10 * 5 + 200 * 25) / 1M * 2
        assert!((t.cost - 0.010_1).abs() < 1e-9, "cost was {}", t.cost);
    }
}
