//! Starting the application when the user logs in: an entry in the
//! desktop's autostart directory, which is the whole of the mechanism and
//! the only record of it. The entry is there, so it is on; it is not, so it
//! is off.
//!
//! What the entry starts is the launcher `install.sh` wrote, which says so
//! in the environment of what it launches. A build run from the source
//! tree has no launcher and is not something to start at login, so there
//! the switch is not offered.

use std::path::{Path, PathBuf};

/// The entry's file. Named for this shell, apart from the Tauri build's
/// own entry, which is left alone.
pub fn entry_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart").join("codeg-native.desktop"))
}

/// The launcher this run was started through, when it was started through one.
pub fn launcher() -> Option<PathBuf> {
    std::env::var_os("CODEG_NATIVE_LAUNCHER").filter(|path| !path.is_empty()).map(PathBuf::from)
}

pub fn is_on() -> bool {
    entry_path().is_some_and(|path| path.is_file())
}

/// A program's path as an `Exec` line takes it: bare when it is plain,
/// quoted (with what a quoted string must escape) when it is not. Quoting
/// is always allowed, but not every tool that reads these entries reads it.
fn exec_word(path: &Path) -> String {
    let path = path.display().to_string();
    let plain = !path.is_empty() && path.chars().all(|c| c.is_ascii_alphanumeric() || "_./+@:-".contains(c));
    if plain {
        return path;
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// The entry's text for a launcher.
pub fn entry_for(launcher: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Codeg\nExec={}\nIcon=codeg-native\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec_word(launcher)
    )
}

/// Write the entry, or take it away.
pub fn set(on: bool, launcher: &Path) -> std::io::Result<()> {
    let path = entry_path().ok_or_else(|| std::io::Error::other("no configuration directory"))?;
    if !on {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, entry_for(launcher))
}

#[cfg(test)]
mod tests {
    use super::entry_for;
    use std::path::Path;

    #[test]
    fn the_entry_starts_the_launcher_it_is_given() {
        let entry = entry_for(Path::new("/home/someone/.local/bin/codeg"));
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains("\nExec=/home/someone/.local/bin/codeg\n"));
        assert!(entry.contains("\nType=Application\n") && entry.contains("\nTerminal=false\n"));
        // A path that is not plain is quoted, and what a quoted string must escape is.
        let entry = entry_for(Path::new("/home/some one/my $bin/codeg"));
        assert!(entry.contains("\nExec=\"/home/some one/my \\$bin/codeg\"\n"), "{entry}");
    }
}
