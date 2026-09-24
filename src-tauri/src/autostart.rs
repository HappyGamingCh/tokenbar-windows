//! "Launch at startup": a value under HKCU\...\CurrentVersion\Run, honoring
//! the on/off switch Task Manager keeps under StartupApproved\Run.
//!
//! The installed and the portable copy use different value names, so
//! uninstalling one never removes the other's entry, and each copy only
//! reports "on" for an entry that starts this very executable.

/// Passed on the command line when Windows starts TokenBar at logon.
pub const ARG: &str = "--autostart";

#[cfg(windows)]
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};

    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY};
    use winreg::{RegKey, RegValue};

    use super::ARG;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// Task Manager's "enabled" marker (first byte 2, no disabled-at time).
    const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const INSTALLED_NAME: &str = "TokenBar";
    const PORTABLE_NAME: &str = "TokenBar (portable)";

    fn name() -> &'static str {
        if crate::config::is_portable() {
            PORTABLE_NAME
        } else {
            INSTALLED_NAME
        }
    }

    fn hkcu() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// The executable a Run value starts: the quoted part, or (for values
    /// written unquoted by older versions) everything before " --" or the
    /// end, trimmed.
    fn exe_of(command: &str) -> PathBuf {
        let c = command.trim();
        if let Some(rest) = c.strip_prefix('"') {
            return PathBuf::from(rest.split('"').next().unwrap_or(""));
        }
        let end = c.find(" --").unwrap_or(c.len());
        PathBuf::from(c[..end].trim())
    }

    fn same_file(a: &Path, b: &Path) -> bool {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }

    fn run_value(name: &str) -> Option<String> {
        hkcu()
            .open_subkey_with_flags(RUN, KEY_READ)
            .ok()?
            .get_value(name)
            .ok()
    }

    /// Task Manager writes a disabled marker with a timestamp in the last 8
    /// bytes; no marker at all means enabled.
    fn approved(name: &str) -> bool {
        let Ok(key) = hkcu().open_subkey_with_flags(APPROVED, KEY_READ) else {
            return true;
        };
        match key.get_raw_value(name) {
            Ok(v) if v.bytes.len() >= 8 => v.bytes.iter().rev().take(8).all(|b| *b == 0),
            _ => true,
        }
    }

    /// The Run command for this executable. Quoted, so a path with spaces
    /// can't start C:\Program.exe instead.
    fn command() -> io::Result<String> {
        Ok(format!("\"{}\" {ARG}", std::env::current_exe()?.display()))
    }

    fn write_run(name: &str) -> io::Result<()> {
        hkcu()
            .open_subkey_with_flags(RUN, KEY_SET_VALUE)?
            .set_value(name, &command()?)
    }

    /// Clears a "disabled" mark Task Manager may have left: only for an
    /// explicit "on" from the user.
    fn approve(name: &str) -> io::Result<()> {
        if let Ok(key) = hkcu().open_subkey_with_flags(APPROVED, KEY_SET_VALUE) {
            key.set_raw_value(
                name,
                &RegValue {
                    vtype: REG_BINARY,
                    bytes: APPROVED_ON.to_vec(),
                },
            )?;
        }
        Ok(())
    }

    fn remove(name: &str) -> io::Result<()> {
        let run = hkcu().open_subkey_with_flags(RUN, KEY_SET_VALUE)?;
        match run.delete_value(name) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        if let Ok(key) = hkcu().open_subkey_with_flags(APPROVED, KEY_SET_VALUE) {
            let _ = key.delete_value(name);
        }
        Ok(())
    }

    fn points_here(name: &str) -> bool {
        let (Some(v), Ok(exe)) = (run_value(name), std::env::current_exe()) else {
            return false;
        };
        same_file(&exe_of(&v), &exe)
    }

    /// On only if the entry starts this executable and Task Manager allows it.
    pub fn is_enabled() -> bool {
        points_here(name()) && approved(name())
    }

    pub fn set(enabled: bool) -> io::Result<()> {
        if enabled {
            write_run(name())?;
            approve(name())
        } else {
            remove(name())
        }
    }

    /// Brings entries written by earlier versions up to date, once per
    /// launch: requote an unquoted path, and move a portable copy's entry
    /// off the name the installer's uninstaller deletes.
    pub fn migrate() {
        // Task Manager's on/off mark is the user's choice: never touched here.
        let current = name();
        if points_here(current) && run_value(current) != command().ok() {
            let _ = write_run(current);
        }
        if current == PORTABLE_NAME && points_here(INSTALLED_NAME) {
            let was_on = approved(INSTALLED_NAME);
            let _ = remove(INSTALLED_NAME);
            if was_on {
                let _ = write_run(PORTABLE_NAME);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn exe_is_read_from_quoted_and_legacy_values() {
            assert_eq!(
                exe_of(r#""C:\Tools\Token Bar\t.exe" --autostart"#),
                PathBuf::from(r"C:\Tools\Token Bar\t.exe")
            );
            assert_eq!(
                exe_of(r"C:\Apps\TokenBar.exe "),
                PathBuf::from(r"C:\Apps\TokenBar.exe")
            );
            assert!(same_file(
                Path::new(r"c:\apps\TOKENBAR.exe"),
                Path::new(r"C:\Apps\TokenBar.exe")
            ));
        }
    }
}

#[cfg(windows)]
pub use imp::{is_enabled, migrate, set};

#[cfg(not(windows))]
pub fn is_enabled() -> bool {
    false
}
#[cfg(not(windows))]
pub fn set(_enabled: bool) -> std::io::Result<()> {
    Err(std::io::Error::other("launch at startup is Windows-only"))
}
#[cfg(not(windows))]
pub fn migrate() {}
