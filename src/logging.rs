//! File logging so debug output never corrupts the TUI screen.
//!
//! Every `eprintln!`-style debug message is routed here instead, appended to a
//! timestamped log file under the XDG state directory.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Resolve the log file path: `$XDG_STATE_HOME/claude-tracker/debug.log`,
/// falling back to `~/.local/state/claude-tracker/debug.log` when unset.
pub(crate) fn log_path() -> PathBuf {
    let state = dirs::state_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .map(|h| h.join(".local").join("state"))
            .unwrap_or_else(|| PathBuf::from("."))
    });
    state.join("claude-tracker").join("debug.log")
}

/// Append a formatted line (with timestamp) to the log file.
pub(crate) fn write_log(args: std::fmt::Arguments<'_>) {
    write_log_to(&log_path(), args);
}

fn write_log_to(path: &Path, args: std::fmt::Arguments<'_>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let _ = writeln!(file, "{ts} {args}");
}

/// Log a line to the debug log file (no-op if the file can't be opened).
#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => {
        $crate::logging::write_log(format_args!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_path_is_under_state_dir() {
        let p = log_path().to_string_lossy().to_string();
        assert!(
            p.contains("claude-tracker") && p.ends_with("debug.log"),
            "unexpected path: {p}"
        );
    }

    #[test]
    fn write_log_appends_timestamped_line() {
        let dir = std::env::temp_dir().join("claude-tracker-log-test");
        let path = dir.join("debug.log");
        let _ = std::fs::remove_dir_all(&dir);

        write_log_to(&path, format_args!("hello {}", 42));
        write_log_to(&path, format_args!("second line"));

        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("hello 42"), "contents: {contents}");
        assert!(contents.contains("second line"), "contents: {contents}");
        assert_eq!(contents.lines().count(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
