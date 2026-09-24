//! Reads Claude Code session logs (~/.claude/projects/**/*.jsonl) and
//! aggregates token usage.
//!
//! Quirks of the log format that matter:
//! - One API response is written as several lines (one per content block),
//!   all sharing `message.id` + `requestId`, so records must be de-duplicated.
//! - Older Claude Code versions wrote the first of those lines mid-stream, with
//!   a partial `output_tokens`. Keeping the max of each field gives the final
//!   numbers (matches ccusage).
//! - After a model fallback, top-level `usage` covers only the model that
//!   answered; `usage.iterations` lists the declined attempt too. An attempt
//!   declined before any output isn't billed, one declined mid-stream bills the
//!   output it had streamed.
//! - Subagent and workflow transcripts live under `<project>/<session-id>/`
//!   and belong to that session's project.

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
    /// The session's start folder (full path), or the encoded log folder
    /// name when no line had a cwd.
    pub project: String,
    pub fast: bool,
    pub input: u64,
    pub output: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    /// Output an attempt streamed before a model fallback declined it:
    /// billed, but not a response of its own.
    pub partial: bool,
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
    uuid: Option<String>,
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
    /// The authoritative cache-write total; `cache_creation` only splits it.
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: u64,
    cache_creation: Option<CacheCreation>,
    speed: Option<String>,
    iterations: Option<Vec<Iteration>>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default)]
    ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    ephemeral_1h_input_tokens: u64,
}

#[derive(Deserialize)]
struct Iteration {
    model: Option<String>,
    #[serde(default)]
    output_tokens: u64,
}

/// One assistant line → its record, plus one for each earlier attempt that
/// a fallback declined mid-stream. `line_id` names the line when it carries
/// no ids at all, so it is still counted (once).
fn parse_line(line: &str, project: &str, line_id: impl FnOnce() -> String) -> Vec<(String, Record)> {
    let mut out = Vec::new();
    if !line.contains("\"usage\"") {
        return out;
    }
    let Ok(l) = serde_json::from_str::<Line>(line) else {
        return out;
    };
    if l.kind.as_deref() != Some("assistant") {
        return out;
    }
    let Some(msg) = l.message else { return out };
    let Some(usage) = msg.usage else { return out };
    let model = msg.model.unwrap_or_default();
    if model.starts_with('<') {
        return out; // "<synthetic>" placeholder messages
    }
    let Some(ts) = l
        .timestamp
        .as_deref()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Local))
    else {
        return out;
    };
    let key = match (msg.id, l.request_id) {
        (Some(id), Some(req)) => format!("{id}:{req}"),
        (Some(id), None) => format!("{id}:"),
        (None, _) => l.uuid.unwrap_or_else(line_id),
    };

    let split = usage
        .cache_creation
        .as_ref()
        .map(|c| (c.ephemeral_5m_input_tokens, c.ephemeral_1h_input_tokens));
    let (cache_write_5m, cache_write_1h) = match (usage.cache_creation_input_tokens, split) {
        (Some(total), Some((_, h))) => {
            let h = h.min(total);
            (total - h, h)
        }
        (Some(total), None) => (total, 0),
        (None, Some(split)) => split,
        (None, None) => (0, 0),
    };

    let blank = Record {
        ts,
        model: String::new(),
        project: project.to_string(),
        fast: false,
        input: 0,
        output: 0,
        cache_write_5m: 0,
        cache_write_1h: 0,
        cache_read: 0,
        partial: true,
    };
    // Every attempt but the last (the one top-level usage describes).
    if let Some(its) = usage.iterations.as_ref().filter(|v| v.len() > 1) {
        for (i, it) in its[..its.len() - 1].iter().enumerate() {
            let Some(m) = it.model.as_ref().filter(|_| it.output_tokens > 0) else {
                continue;
            };
            out.push((
                format!("{key}#{i}"),
                Record {
                    model: m.clone(),
                    output: it.output_tokens,
                    ..blank.clone()
                },
            ));
        }
    }
    out.push((
        key,
        Record {
            model,
            fast: usage.speed.as_deref() == Some("fast"),
            input: usage.input_tokens,
            output: usage.output_tokens,
            cache_write_5m,
            cache_write_1h,
            cache_read: usage.cache_read_input_tokens,
            partial: false,
            ..blank
        },
    ));
    out
}

// --- incremental scanner ---

pub struct Scanner {
    root: PathBuf,
    /// Bytes already consumed per file (always at a line boundary).
    offsets: HashMap<PathBuf, u64>,
    /// Project per session file: the folder the session started in (first
    /// cwd seen). Per-message cwd changes when Claude cd-s into subfolders.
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
        // The first scan always counts as a change, even with no logs yet,
        // so the UI leaves its loading state.
        let mut changed = !self.loaded;
        self.loaded = true;
        let mut files = Vec::new();
        if std::fs::read_dir(&self.root).is_err() {
            return changed; // no logs yet, or unreadable right now: keep what we have
        }
        collect_jsonl(&self.root, &mut files);
        // Session files before their subagent folders, so a subagent's
        // project can come from its session.
        files.sort_by_key(|(p, _)| (p.components().count(), p.clone()));

        // A log that was deleted (cleanupPeriodDays, a removed project) or
        // rewritten shorter: records can't be traced back to one file
        // (resumed sessions repeat messages), so start over from scratch.
        let lens: HashMap<&PathBuf, u64> = files.iter().map(|(p, l)| (p, *l)).collect();
        let stale = self.offsets.iter().any(|(p, &off)| match lens.get(p) {
            Some(&len) => len < off,
            None => {
                matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            }
        });
        if stale {
            self.offsets.clear();
            self.file_project.clear();
            self.records.clear();
            changed = true;
        }

        for (path, len) in &files {
            let offset = self.offsets.get(path).copied().unwrap_or(0);
            if *len <= offset {
                continue;
            }
            match self.read_from(path, offset) {
                Ok(consumed) => {
                    self.offsets.insert(path.clone(), offset + consumed);
                    // A file ending in a half-written line isn't a change
                    // until the line is complete.
                    changed |= consumed > 0;
                }
                Err(_) => continue, // locked or vanished; try next tick
            }
        }
        changed
    }

    /// `<root>/<project>/<session-id>/.../x.jsonl` → `<root>/<project>/<session-id>.jsonl`
    fn session_file(&self, path: &Path) -> Option<PathBuf> {
        let rel = path.strip_prefix(&self.root).ok()?;
        let mut parts = rel.components();
        let (project, session) = (parts.next()?, parts.next()?);
        parts.next()?; // at least one level below the session folder
        let mut name = session.as_os_str().to_os_string();
        name.push(".jsonl");
        Some(self.root.join(project).join(name))
    }

    /// First cwd in a file, cached in `file_project`.
    fn first_cwd(&mut self, path: &Path) -> Option<String> {
        if let Some(p) = self.file_project.get(path) {
            return Some(p.clone());
        }
        let reader = BufReader::new(File::open(path).ok()?);
        // The cwd comes within the first few lines of a session.
        for line in reader.split(b'\n').map_while(Result::ok).take(200) {
            let Ok(line) = std::str::from_utf8(&line) else {
                continue;
            };
            if let Some(cwd) = cwd_of(line) {
                self.file_project.insert(path.to_path_buf(), cwd.clone());
                return Some(cwd);
            }
        }
        None
    }

    /// Streams complete lines from `start`; returns the bytes consumed.
    fn read_from(&mut self, path: &Path, start: u64) -> std::io::Result<u64> {
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(start))?;
        let mut reader = BufReader::with_capacity(1 << 16, f);
        let inherited = self.session_file(path).and_then(|s| self.first_cwd(&s));
        let fallback = folder_of(&self.root, path);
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
            let at = start + consumed;
            consumed += n as u64;
            let Ok(line) = std::str::from_utf8(&buf[..n - 1]) else {
                continue;
            };
            if inherited.is_none() && !self.file_project.contains_key(path) {
                if let Some(cwd) = cwd_of(line) {
                    self.file_project.insert(path.to_path_buf(), cwd);
                }
            }
            let project = inherited
                .as_deref()
                .or_else(|| self.file_project.get(path).map(String::as_str))
                .unwrap_or(&fallback);
            let line_id = || format!("{}#{at}", path.display());
            for (key, rec) in parse_line(line, project, line_id) {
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
        let time_now = now.time();
        let from_day = match range {
            Range::Today => Some(today),
            Range::Week => Some(today - Duration::days(6)),
            Range::Month => Some(today - Duration::days(29)),
            Range::All => None,
        };
        let chart_from = today - Duration::days(29);
        let five_hours_ago = now - Duration::hours(5);
        let yesterday = today - Duration::days(1);
        let (week_ago, two_weeks_ago) = (today - Duration::days(7), today - Duration::days(13));

        let mut total = Totals::default();
        let mut last_5h = Totals::default();
        let mut today_totals = Totals::default();
        let mut yesterday_so_far = Totals::default();
        let mut prev_week_so_far = Totals::default();
        let mut by_model: HashMap<&str, Totals> = HashMap::new();
        let mut by_project: HashMap<String, (&str, Totals)> = HashMap::new();
        let mut by_day: HashMap<NaiveDate, Totals> = HashMap::new();

        for r in self.records.values() {
            let day = r.ts.date_naive();
            // Baselines for "vs yesterday" / "vs the week before", cut at
            // the same local time of day as now.
            let before_now_of_day = r.ts.time() <= time_now;
            if day == today {
                today_totals.add(r);
            } else if day == yesterday && before_now_of_day {
                yesterday_so_far.add(r);
            }
            if day >= two_weeks_ago && (day < week_ago || (day == week_ago && before_now_of_day)) {
                prev_week_so_far.add(r);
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
            by_project
                .entry(r.project.to_lowercase().replace('\\', "/"))
                .or_insert((r.project.as_str(), Totals::default()))
                .1
                .add(r);
        }

        let daily = (0..30)
            .map(|i| {
                let d = chart_from + Duration::days(i);
                Named {
                    name: d.format("%Y-%m-%d").to_string(),
                    path: None,
                    totals: by_day.remove(&d).unwrap_or_default(),
                }
            })
            .collect();

        let mut by_model: Vec<Named> = by_model
            .into_iter()
            .map(|(name, totals)| Named {
                name: name.to_string(),
                path: None,
                totals,
            })
            .collect();
        by_model.sort_by_key(|n| std::cmp::Reverse(n.totals.tokens()));

        Summary {
            loaded: self.loaded,
            has_any: !self.records.is_empty(),
            updated_at: now.to_rfc3339(),
            total,
            today: today_totals,
            yesterday_so_far,
            prev_week_so_far,
            last_5h,
            by_model,
            by_project: projects(by_project.into_values().collect()),
            daily,
        }
    }
}

/// Folder names for the project rows: the last path segment, with parent
/// segments added only where two different projects would read the same.
fn projects(mut rows: Vec<(&str, Totals)>) -> Vec<Named> {
    rows.sort_by_key(|(_, t)| std::cmp::Reverse(t.tokens()));
    let segs: Vec<Vec<&str>> = rows.iter().map(|(p, _)| segments(p)).collect();
    let mut depth = vec![1usize; rows.len()];
    let label = |i: usize, depth: &[usize]| {
        let s = &segs[i];
        let sep = if rows[i].0.contains('\\') { "\\" } else { "/" };
        s[s.len().saturating_sub(depth[i])..].join(sep)
    };
    loop {
        let labels: Vec<String> = (0..rows.len()).map(|i| label(i, &depth)).collect();
        let mut grew = false;
        for i in 0..rows.len() {
            let clash = labels
                .iter()
                .enumerate()
                .any(|(j, l)| j != i && l.eq_ignore_ascii_case(&labels[i]));
            if clash && depth[i] < segs[i].len() {
                depth[i] += 1;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let labels: Vec<String> = (0..rows.len()).map(|i| label(i, &depth)).collect();
    rows.into_iter()
        .zip(labels)
        .map(|((path, totals), name)| Named {
            name,
            path: Some(path.to_string()),
            totals,
        })
        .collect()
}

/// Path segments of a cwd ("C:\a\b" → [C:, a, b]); for an encoded log folder
/// name ("C--Users-MSI-Desktop-Token", no cwd seen) just its last word.
fn segments(project: &str) -> Vec<&str> {
    let s: Vec<&str> = if project.contains(['\\', '/']) {
        project.split(['\\', '/']).filter(|p| !p.is_empty()).collect()
    } else if project.contains(':') {
        vec![project] // a drive root, "D:"
    } else {
        project.rsplit('-').find(|p| !p.is_empty()).into_iter().collect()
    };
    if s.is_empty() {
        vec![project]
    } else {
        s
    }
}

/// The cwd a log line carries, without a trailing separator ("D:\" → "D:").
fn cwd_of(line: &str) -> Option<String> {
    if !line.contains("\"cwd\"") {
        return None;
    }
    let cwd = serde_json::from_str::<CwdOnly>(line).ok()?.cwd?;
    let trimmed = cwd.trim_end_matches(['\\', '/']);
    let cwd = if trimmed.is_empty() { cwd.as_str() } else { trimmed };
    (!cwd.is_empty()).then(|| cwd.to_string())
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

/// The encoded log folder a file sits in ("C--Users-MSI-Desktop-Token"),
/// used as the project when no line has a cwd.
fn folder_of(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .ok()
        .and_then(|p| p.components().next())
        .filter(|_| path.parent() != Some(root))
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_else(|| "(unknown)".to_string())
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
        if !r.partial {
            self.messages += 1;
        }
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
    /// Full folder path, for project rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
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
    /// Yesterday up to the current time of day.
    pub yesterday_so_far: Totals,
    /// The 7 days before this week's range, up to the current time of day.
    pub prev_week_so_far: Totals,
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

    fn one(line: &str) -> Vec<(String, Record)> {
        parse_line(line, "p", || "line#0".into())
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
        let p = &s.summary(Range::All).by_project[0];
        assert_eq!(
            (p.name.as_str(), p.path.as_deref()),
            ("Demo", Some("C:/proj/Demo"))
        );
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
        assert!(!s.refresh(), "a half-written line is not a change");
        assert_eq!(s.summary(Range::All).total.messages, 1);
        writeln!(f).unwrap();
        assert!(s.refresh());
        assert_eq!(s.summary(Range::All).total.messages, 2);
    }

    #[test]
    fn a_deleted_log_is_dropped_from_the_totals() {
        let now = Local::now().to_rfc3339();
        let (dir, mut s, _) = scanner_with(&[line("m1", "r1", 5, &now)]);
        let other = dir.path().join("C--proj-Gone");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("s2.jsonl"), line("m2", "r2", 9, &now) + "\n").unwrap();
        s.refresh();
        assert_eq!(s.summary(Range::All).total.messages, 2);
        std::fs::remove_dir_all(&other).unwrap();
        assert!(s.refresh());
        assert_eq!(s.summary(Range::All).total.messages, 1);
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
        // Ten days ago falls in the week before this week's range.
        assert_eq!(s.summary(Range::Week).prev_week_so_far.messages, 1);
    }

    #[test]
    fn a_fallback_bills_the_declined_attempts_streamed_output_only() {
        let now = Local::now().to_rfc3339();
        let l = format!(
            r#"{{"type":"assistant","requestId":"r","timestamp":"{now}","message":{{"id":"m","model":"claude-opus-4-8","usage":{{"input_tokens":3,"output_tokens":463,"cache_creation_input_tokens":0,"cache_read_input_tokens":900,"cache_creation":{{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":1538}},"iterations":[{{"type":"message","model":"claude-fable-5","output_tokens":699}},{{"type":"message","model":"claude-fable-5","output_tokens":0}},{{"type":"fallback_message","model":"claude-opus-4-8","output_tokens":463}}]}}}}}}"#
        );
        let recs = one(&l);
        assert_eq!(recs.len(), 2, "declined-before-output attempt is not billed");
        let (k0, partial) = &recs[0];
        assert_eq!(
            (k0.as_str(), partial.model.as_str(), partial.output),
            ("m:r#0", "claude-fable-5", 699)
        );
        assert!(partial.partial && partial.input == 0 && partial.cache_read == 0);
        let (k1, served) = &recs[1];
        assert_eq!((k1.as_str(), served.model.as_str()), ("m:r", "claude-opus-4-8"));
        // The total is authoritative: the 1h breakdown belongs to the declined attempt.
        assert_eq!((served.cache_write_5m, served.cache_write_1h), (0, 0));
        assert!(!served.partial);
    }

    #[test]
    fn cache_breakdown_only_splits_the_total() {
        let now = Local::now().to_rfc3339();
        let with = |fields: &str| {
            let l = format!(
                r#"{{"type":"assistant","requestId":"r","timestamp":"{now}","message":{{"id":"m","model":"claude-opus-5","usage":{{{fields}}}}}}}"#
            );
            let r = &one(&l)[0].1;
            (r.cache_write_5m, r.cache_write_1h)
        };
        let split = r#""cache_creation":{"ephemeral_5m_input_tokens":40,"ephemeral_1h_input_tokens":60}"#;
        assert_eq!(
            with(&format!(r#""cache_creation_input_tokens":100,{split}"#)),
            (40, 60)
        );
        assert_eq!(
            with(&format!(r#""cache_creation_input_tokens":30,{split}"#)),
            (0, 30)
        );
        assert_eq!(with(r#""cache_creation_input_tokens":70"#), (70, 0));
        assert_eq!(with(split), (40, 60), "old logs with only the breakdown");
    }

    #[test]
    fn lines_without_ids_are_still_counted() {
        let now = Local::now().to_rfc3339();
        let no_req = format!(
            r#"{{"type":"assistant","timestamp":"{now}","message":{{"id":"m","model":"claude-opus-5","usage":{{"output_tokens":5}}}}}}"#
        );
        assert_eq!(one(&no_req)[0].0, "m:");
        let bare = format!(
            r#"{{"type":"assistant","uuid":"u1","timestamp":"{now}","message":{{"model":"claude-opus-5","usage":{{"output_tokens":5}}}}}}"#
        );
        assert_eq!(one(&bare)[0].0, "u1");
        let nothing = format!(
            r#"{{"type":"assistant","timestamp":"{now}","message":{{"model":"claude-opus-5","usage":{{"output_tokens":5}}}}}}"#
        );
        assert_eq!(one(&nothing)[0].0, "line#0");
    }

    #[test]
    fn subagent_logs_belong_to_their_sessions_project() {
        let now = Local::now().to_rfc3339();
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--work-Token");
        let sub = proj.join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let at = |cwd: &str, id: &str| {
            format!(
                r#"{{"type":"assistant","requestId":"r{id}","timestamp":"{now}","cwd":"{cwd}","message":{{"id":"{id}","model":"claude-opus-5","usage":{{"output_tokens":5}}}}}}"#
            )
        };
        std::fs::write(proj.join("sess.jsonl"), at("C:/work/Token", "a") + "\n").unwrap();
        std::fs::write(sub.join("agent-1.jsonl"), at("C:/work/Token/app/src", "b") + "\n").unwrap();
        let mut s = Scanner::with_root(dir.path().to_path_buf());
        s.refresh();
        let rows = s.summary(Range::All).by_project;
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].name.as_str(), rows[0].totals.messages), ("Token", 2));
    }

    #[test]
    fn same_named_folders_stay_apart_and_get_a_parent() {
        let rows = projects(vec![
            (r"C:\work\clientA\app", Totals::default()),
            (r"D:\personal\app", Totals::default()),
            ("D:", Totals::default()),
            ("C--Users-MSI-Claude-Projects--------", Totals::default()),
        ]);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, [r"clientA\app", r"personal\app", "D:", "Projects"]);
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
