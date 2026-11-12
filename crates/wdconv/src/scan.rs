//! Directory traversal, natural ordering, and source tree construction.

use crate::error::Error;
use crate::model::{SourceFile, SourceNode};
use crate::options::ConvertOptions;
use crate::report::{Report, Warning, WarningKind};
use crate::util::compare_natural;
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};

/// The complete scanned source directory tree.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceTree {
    /// Canonical filesystem root of the scanned directory.
    pub root: PathBuf,
    /// Top-level entries (files and directories) ordered by natural sort.
    pub nodes: Vec<SourceNode>,
    /// Maximum nesting depth observed during scanning.
    pub max_depth_seen: usize,
}

impl SourceTree {
    /// Returns the total count of convertible source documents in the tree.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.nodes.iter().map(SourceNode::file_count).sum()
    }
}

impl SourceNode {
    /// Returns the total count of convertible documents contained in this node.
    #[must_use]
    pub fn file_count(&self) -> usize {
        match self {
            Self::File(_) => 1,
            Self::Dir { children, .. } => children.iter().map(Self::file_count).sum(),
        }
    }

    /// Returns `true` if this node or any of its descendants contains a convertible file.
    #[must_use]
    pub fn has_convertible_files(&self) -> bool {
        match self {
            Self::File(_) => true,
            Self::Dir { children, .. } => children.iter().any(Self::has_convertible_files),
        }
    }

    /// Returns the natural sort key and entry type for tie-breaking.
    fn sort_key(&self) -> (String, bool) {
        match self {
            // Files sort by file stem; is_file = true
            Self::File(file) => {
                let stem = file
                    .path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                (stem, true)
            }
            // Folders sort by folder name; is_file = false
            Self::Dir { name, .. } => (name.clone(), false),
        }
    }
}

/// Supported file extensions in the MVP (case-insensitive, no dot).
pub const SUPPORTED_EXTENSIONS: &[&str] = &["html", "htm", "xhtml"];

/// Recursively scans an input folder according to layout, sorting, and safety rules.
///
/// # Errors
///
/// Returns [`Error`] if:
/// - The input path does not exist or is not a directory.
/// - Directory recursion exceeds `options.max_depth`.
/// - Scanned file count exceeds `options.max_file_count`.
/// - No convertible documents are found in the entire folder tree.
pub fn scan_dir(
    input: impl AsRef<Path>,
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<SourceTree, Error> {
    let input_path = input.as_ref();
    info!(path = %input_path.display(), "scanning input directory");
    if !input_path.exists() {
        return Err(Error::NotFound(input_path.to_path_buf()));
    }
    if !input_path.is_dir() {
        return Err(Error::NotADirectory(input_path.to_path_buf()));
    }

    let canonical_root = input_path
        .canonicalize()
        .map_err(|e| Error::io(e, input_path))?;
    let mut file_count = 0;
    let mut max_depth_seen = 0;

    let nodes = scan_dir_recursive(
        &canonical_root,
        Path::new(""),
        0,
        &canonical_root,
        options,
        report,
        &mut file_count,
        &mut max_depth_seen,
    )?;

    if nodes.is_empty() || !nodes.iter().any(SourceNode::has_convertible_files) {
        return Err(Error::EmptyInput(input_path.to_path_buf()));
    }

    // Rule 7: Single summary warning if depth exceeds 4
    if max_depth_seen > 4 {
        warn!(
            depth = max_depth_seen,
            "directory tree nesting exceeds 4 levels; some e-readers may display deep TOC hierarchies poorly"
        );
        report.push_warning(Warning::new(
            WarningKind::DeepNesting,
            format!(
                "directory tree nesting exceeds 4 levels (depth {max_depth_seen}); some e-readers may display deep TOC hierarchies poorly"
            ),
        ));
    }

    // Language validation: non-fatal warning if tag doesn't conform to BCP 47
    if !crate::options::validate_bcp47_shape(&options.language) {
        warn!(tag = %options.language, "language tag does not conform to standard BCP 47 formatting");
        report.push_warning(Warning::new(
            WarningKind::InvalidLanguageTag,
            format!(
                "language tag '{}' does not conform to standard BCP 47 formatting",
                options.language
            ),
        ));
    }

    info!(
        files = file_count,
        max_depth = max_depth_seen,
        "scan complete"
    );
    Ok(SourceTree {
        root: canonical_root,
        nodes,
        max_depth_seen,
    })
}

#[allow(clippy::too_many_arguments)]
fn scan_dir_recursive(
    dir: &Path,
    rel_dir: &Path,
    depth: usize,
    canonical_root: &Path,
    options: &ConvertOptions,
    report: &mut Report,
    file_count: &mut usize,
    max_depth_seen: &mut usize,
) -> Result<Vec<SourceNode>, Error> {
    if depth > options.max_depth {
        return Err(Error::MaxDepthExceeded {
            max_depth: options.max_depth,
            path: dir.to_path_buf(),
        });
    }

    *max_depth_seen = (*max_depth_seen).max(depth);

    let entries = fs::read_dir(dir).map_err(|e| Error::io(e, dir))?;
    let mut nodes = Vec::new();

    for entry in entries {
        let entry = entry.map_err(|e| Error::io(e, dir))?;
        let path = entry.path();

        // Symlink detection (Rule 10): do not follow symlinks
        let symlink_meta = fs::symlink_metadata(&path).map_err(|e| Error::io(e, &path))?;
        if symlink_meta.file_type().is_symlink() {
            report.push_warning(Warning::with_path(
                &path,
                WarningKind::SymlinkSkipped,
                "skipping symlink; symlinks are not followed for security",
            ));
            continue;
        }

        // Verify path confinement: canonical path must stay within root
        let canonical_entry = match path.canonicalize() {
            Ok(p) => p,
            Err(e) => {
                report.push_warning(Warning::with_path(
                    &path,
                    WarningKind::Other,
                    format!("skipping unresolvable path: {e}"),
                ));
                continue;
            }
        };

        if !canonical_entry.starts_with(canonical_root) {
            report.push_warning(Warning::with_path(
                &path,
                WarningKind::Other,
                "skipping path resolving outside of root",
            ));
            continue;
        }
        let path = canonical_entry;

        let raw_name = entry.file_name();
        let name_lossy = raw_name.to_string_lossy();

        // Check for non-UTF8 filename bytes
        if raw_name.to_str().is_none() {
            report.push_warning(Warning::with_path(
                &path,
                WarningKind::NonUtf8Filename,
                format!("filename '{name_lossy}' is not valid UTF-8; using lossy conversion"),
            ));
        }

        // Rule 8: Silent ignore rules
        let name = name_lossy.trim();
        if name.starts_with('.')
            || name.eq_ignore_ascii_case("metadata.txt")
            || name.eq_ignore_ascii_case(".DS_Store")
            || name.eq_ignore_ascii_case("Thumbs.db")
            || name.eq_ignore_ascii_case("desktop.ini")
        {
            continue;
        }

        let child_rel = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(name)
        } else {
            rel_dir.join(name)
        };

        if symlink_meta.is_dir() {
            let children = scan_dir_recursive(
                &path,
                &child_rel,
                depth + 1,
                canonical_root,
                options,
                report,
                file_count,
                max_depth_seen,
            )?;

            // Rule 6: Section with no convertible files anywhere in subtree is omitted
            if children.iter().any(SourceNode::has_convertible_files) {
                nodes.push(SourceNode::Dir {
                    name: name.to_string(),
                    rel: child_rel,
                    children,
                });
            } else {
                report.push_warning(Warning::with_path(
                    &child_rel,
                    WarningKind::EmptySectionOmitted,
                    format!("omitting empty section '{name}' (no convertible files in subtree)"),
                ));
            }
        } else if symlink_meta.is_file() {
            if is_cover_file(&path, canonical_root, options) {
                continue;
            }

            *file_count += 1;
            if *file_count > options.max_file_count {
                return Err(Error::ResourceLimitExceeded(format!(
                    "file count exceeded limit of {}",
                    options.max_file_count
                )));
            }

            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();

            if options.is_extension_supported(&ext) {
                let file_len = symlink_meta.len();
                if file_len > options.max_file_size {
                    return Err(Error::ResourceLimitExceeded(format!(
                        "file '{}' size ({} bytes) exceeded limit of {} bytes",
                        child_rel.display(),
                        file_len,
                        options.max_file_size
                    )));
                }

                debug!(path = %child_rel.display(), ext = %ext, bytes = file_len, "discovered source file");
                nodes.push(SourceNode::File(SourceFile {
                    path,
                    rel: child_rel,
                    ext,
                }));
            } else {
                // Rule 9: Unsupported extension skipped with warning
                warn!(path = %child_rel.display(), ext = %ext, "skipping unsupported file extension");
                report.push_warning(Warning::with_path(
                    &child_rel,
                    WarningKind::UnsupportedExtension,
                    format!("skipping unsupported file extension: '{ext}'"),
                ));
            }
        }
    }

    // Rule 1: Natural sort ordering in folder
    nodes.sort_by(|a, b| {
        let (key_a, is_file_a) = a.sort_key();
        let (key_b, is_file_b) = b.sort_key();

        match compare_natural(&key_a, &key_b) {
            Ordering::Equal => {
                // Tie breaker: files before folders
                match (is_file_a, is_file_b) {
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    _ => a.rel_path().cmp(b.rel_path()),
                }
            }
            ord => ord,
        }
    });

    Ok(nodes)
}

pub(crate) fn is_cover_file(path: &Path, canonical_root: &Path, options: &ConvertOptions) -> bool {
    if let Some(ref cover) = options.cover {
        let cover_resolved = if cover.is_relative() {
            canonical_root.join(cover)
        } else {
            cover.clone()
        };
        if let Ok(cover_canonical) = cover_resolved.canonicalize() {
            if path == cover_canonical {
                return true;
            }
        } else if path == cover_resolved {
            return true;
        }
        return false;
    }

    if path.parent() == Some(canonical_root) {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            if stem.eq_ignore_ascii_case("cover") {
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    let ext_lower = ext.to_ascii_lowercase();
                    if matches!(ext_lower.as_str(), "png" | "jpg" | "jpeg" | "gif" | "svg") {
                        return true;
                    }
                }
            }
        }
    }

    false
}

impl SourceNode {
    fn rel_path(&self) -> &Path {
        match self {
            Self::File(file) => &file.rel,
            Self::Dir { rel, .. } => rel,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scan_canonical_path_confinement() {
        let temp = tempfile::tempdir().unwrap();
        let ch1 = temp.path().join("01_chapter.html");
        fs::write(&ch1, "<html><body><h1>Chapter 1</h1></body></html>").unwrap();

        let opts = ConvertOptions::builder()
            .title("Test")
            .author("Author")
            .build()
            .unwrap();
        let mut report = Report::new();
        let tree = scan_dir(temp.path(), &opts, &mut report).unwrap();

        assert_eq!(tree.nodes.len(), 1);
        let canonical_ch1 = ch1.canonicalize().unwrap();
        match &tree.nodes[0] {
            SourceNode::File(file) => {
                assert_eq!(file.path, canonical_ch1);
                assert_eq!(file.rel, Path::new("01_chapter.html"));
            }
            _ => panic!("expected File node"),
        }
        assert!(!report.has_warnings());
    }
}
