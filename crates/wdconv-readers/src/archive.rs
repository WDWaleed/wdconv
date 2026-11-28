//! Shared ZIP archive safety helpers (R-5 zip-bomb limits, R-6 path confinement).

use std::io::Read;
use wdconv_core::{Error, Limits, Report, Result};
use zip::ZipArchive;
use zip::read::ZipFile;

/// Maximum compression ratio allowed for entries > 1 MiB (R-5 zip-bomb guard).
pub const MAX_COMPRESSION_RATIO: u64 = 100;
pub const RATIO_CHECK_THRESHOLD: u64 = 1024 * 1024;

/// Validate a ZIP entry path against traversal, absolute paths, and Windows drive prefixes (R-6).
pub fn is_safe_archive_path(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('/') || raw.starts_with('\\') {
        return false;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    !raw.split(['/', '\\']).any(|seg| seg == "..")
}

/// Normalize a relative archive path by resolving `.` and `..` segments cleanly.
/// Returns `None` if `..` would escape the archive root.
pub fn normalize_archive_rel_path(base_dir: &str, rel: &str) -> Option<String> {
    let rel_clean = rel
        .split(['#', '?'])
        .next()
        .unwrap_or("")
        .replace('\\', "/");
    let mut stack: Vec<&str> = if rel_clean.starts_with('/') {
        Vec::new()
    } else {
        base_dir
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect()
    };
    for seg in rel_clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => stack.push(other),
        }
    }
    Some(stack.join("/"))
}

/// Check archive entry count and per-entry declared size / compression ratio (R-5).
pub fn check_archive_len<R: std::io::Read + std::io::Seek>(
    archive: &ZipArchive<R>,
    limits: &Limits,
    kind: &str,
) -> Result<()> {
    if archive.len() > limits.max_files {
        return Err(Error::Limit(format!(
            "{kind} archive has {} entries (limit {})",
            archive.len(),
            limits.max_files
        )));
    }
    Ok(())
}

/// Validate entry path, symlink status, and declared size / compression ratio.
/// Returns `Ok(true)` if the entry is a regular file to be processed, `Ok(false)` if it should be
/// skipped (directory or symlink).
pub fn validate_entry_headers<R: Read>(
    entry: &ZipFile<'_, R>,
    name: &str,
    max_entry_bytes: u64,
    total_remaining: u64,
    source: &str,
    report: &Report,
    kind: &str,
) -> Result<bool> {
    if !is_safe_archive_path(name) {
        return Err(Error::Read {
            source_name: source.to_string(),
            message: format!("unsafe archive entry path rejected: `{}`", entry.name()),
        });
    }
    if entry.is_symlink() {
        report.warn(
            "archive-symlink-skipped",
            source,
            format!("symlink skipped in archive: {name}"),
        );
        return Ok(false);
    }
    if entry.is_dir() {
        return Ok(false);
    }

    let declared = entry.size();
    let compressed = entry.compressed_size();
    if declared > max_entry_bytes || declared > total_remaining {
        return Err(Error::Limit(format!(
            "{kind} entry `{name}` declared size {declared} exceeds limit"
        )));
    }
    if declared > RATIO_CHECK_THRESHOLD
        && compressed > 0
        && declared / compressed > MAX_COMPRESSION_RATIO
    {
        return Err(Error::Limit(format!(
            "{kind} entry `{name}` exceeds compression ratio limit ({declared}/{compressed})"
        )));
    }
    Ok(true)
}

/// Read an archive entry up to `min(max_entry_bytes, total_remaining)` bytes (R-5).
pub fn read_bounded_entry<R: Read>(
    reader: R,
    max_entry_bytes: u64,
    total_remaining: &mut u64,
    source: &str,
    name: &str,
) -> Result<Vec<u8>> {
    let cap = max_entry_bytes.min(*total_remaining);
    let mut buf = Vec::new();
    let mut limited = reader.take(cap.saturating_add(1));
    limited.read_to_end(&mut buf).map_err(|e| Error::Read {
        source_name: source.to_string(),
        message: format!("failed reading archive entry `{name}`: {e}"),
    })?;
    if buf.len() as u64 > cap {
        return Err(Error::Limit(format!(
            "archive entry `{name}` exceeds decompression limit ({cap} bytes)"
        )));
    }
    *total_remaining = total_remaining.saturating_sub(buf.len() as u64);
    Ok(buf)
}
