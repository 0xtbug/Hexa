//! Each plugin's log file, kept small by rotation.

use std::io::Write as _;
use std::path::Path;

/// A log file is rotated to `.1` once it reaches this size.
pub const LOG_LIMIT: u64 = 1 << 20;

/// Appends a line, rotating first if the file is full. Logging never fails
/// a plugin call, so errors are ignored.
pub(crate) fn append_line(path: &Path, line: &str) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= LOG_LIMIT) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}
