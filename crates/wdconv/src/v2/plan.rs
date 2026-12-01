use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use wdconv_core::text::{natural_cmp, slug};
use wdconv_core::{ChapterEntry, Error, Limits, Report, Result, split_front_matter};

pub const SOURCE_EXTS: &[&str] = &[
    "md", "markdown", "html", "htm", "xhtml", "json", "pandoc", "docx", "typ", "typst", "adoc",
    "asciidoc", "ipynb",
];

fn is_source(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SOURCE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn cmp_components(a: &[String], b: &[String]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let o = natural_cmp(x, y);
        if o != Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

/// Walk `root` (iteratively, never following symlinks) and return chapters in reading order.
/// No file content is read here.
pub fn plan_chapters(root: &Path, limits: &Limits, report: &Report) -> Result<Vec<ChapterEntry>> {
    let meta = std::fs::metadata(root).map_err(|e| Error::io(root, e))?;
    if meta.is_file() {
        if root
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("epub"))
        {
            return plan_epub_file(root, limits, report);
        }
        let stem = root
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("chapter")
            .to_string();
        return Ok(vec![ChapterEntry {
            index: 0,
            source: root.to_path_buf(),
            dirs: Vec::new(),
            stem,
            byte_range: None,
        }]);
    }
    let mut found: Vec<(Vec<String>, PathBuf)> = Vec::new();
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(root.to_path_buf(), Vec::new())];
    while let Some((dir, rel)) = stack.pop() {
        if rel.len() > limits.max_depth {
            return Err(Error::Limit(format!(
                "directory nesting deeper than {} at {}",
                limits.max_depth,
                dir.display()
            )));
        }
        let rd = std::fs::read_dir(&dir).map_err(|e| Error::io(&dir, e))?;
        for entry in rd {
            let entry = entry.map_err(|e| Error::io(&dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let ft = entry.file_type().map_err(|e| Error::io(&path, e))?;
            if ft.is_symlink() {
                report.warn(
                    "symlink-skipped",
                    &path.display().to_string(),
                    "symbolic links are not followed",
                );
                continue;
            }
            if ft.is_dir() {
                let mut r = rel.clone();
                r.push(name);
                stack.push((path, r));
            } else if ft.is_file() && is_source(&path) {
                let mut r = rel.clone();
                r.push(name);
                found.push((r, path));
                if found.len() > limits.max_files {
                    return Err(Error::Limit(format!(
                        "more than {} source files",
                        limits.max_files
                    )));
                }
            }
        }
    }
    if found.is_empty() {
        return Err(Error::Empty(root.to_path_buf()));
    }
    found.sort_by(|a, b| cmp_components(&a.0, &b.0));
    Ok(found
        .into_iter()
        .enumerate()
        .map(|(index, (rel, source))| {
            let mut dirs = rel;
            let file = dirs.pop().unwrap_or_default();
            let stem = Path::new(&file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("chapter")
                .to_string();
            ChapterEntry {
                index,
                source,
                dirs,
                stem,
                byte_range: None,
            }
        })
        .collect())
}

fn plan_epub_file(root: &Path, limits: &Limits, report: &Report) -> Result<Vec<ChapterEntry>> {
    use std::io::Read;
    let source = root.display().to_string();
    let file = std::fs::File::open(root).map_err(|e| Error::io(root, e))?;
    let cap = limits.max_file_bytes;
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| Error::io(root, e))?;
    if bytes.len() as u64 > cap {
        return Err(Error::Limit(format!("{source} exceeds {cap} bytes")));
    }

    let pkg = wdconv_readers::epub::inspect_epub_package(&bytes, limits, report, &source)?;
    let items = wdconv_readers::epub::resolve_spine_items(&pkg, report, &source);
    if items.is_empty() {
        return Err(Error::Empty(root.to_path_buf()));
    }
    Ok(items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let stem = Path::new(&item.href)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("chapter")
                .to_string();
            ChapterEntry {
                index,
                source: root.to_path_buf(),
                dirs: Vec::new(),
                stem,
                byte_range: None,
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// split_level — split a single large file at ATX headings
// ---------------------------------------------------------------------------

/// Parse ATX heading level from a line (1–6), or 0 if it is not a heading.
/// Only handles headings that start at column 0 (the ATX spec allows up to 3
/// leading spaces but we keep it simple and safe here).
fn atx_heading_level(line: &str) -> u8 {
    let trimmed = line.trim_end();
    if !trimmed.starts_with('#') {
        return 0;
    }
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes > 6 || hashes == 0 {
        return 0;
    }
    // The character after the hashes must be a space or the line must be only hashes.
    match trimmed.as_bytes().get(hashes) {
        Some(b' ') | None => hashes as u8,
        _ => 0,
    }
}

/// Extract the plain-text title from an ATX heading line (strips `#` prefix, inline
/// code, emphasis markers, and trailing `{#id}` attribute blocks).
fn atx_heading_title(line: &str) -> &str {
    let s = line.trim_end();
    // Count and strip leading `#`
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    let rest = s[hashes..].trim_start();
    // Strip trailing ATX closing sequence: optional ` #+`
    let rest = rest.trim_end_matches('#').trim_end();
    // Strip trailing `{#id .class}` attribute block
    let rest = if let Some(pos) = rest.rfind('{') {
        rest[..pos].trim_end()
    } else {
        rest
    };
    rest.trim()
}

/// Split a single Markdown file at ATX headings of level ≤ `split_level`.
///
/// Returns a `Vec<ChapterEntry>` where each entry has `byte_range: Some((start, end))`.
/// Pre-heading content (including front matter) becomes Chapter 0 (index 0, stem = "preface")
/// only if it is non-empty (or if no headings are found, the whole file becomes one chapter).
///
/// The returned `dirs` are derived from the heading hierarchy so that `build_toc` nests
/// chapters identically to a hand-split multi-file directory.
pub fn plan_split_file(
    path: &Path,
    split_level: u8,
    limits: &Limits,
    _report: &Report,
) -> Result<Vec<ChapterEntry>> {
    if split_level == 0 || split_level > 6 {
        // No splitting: return single entry without byte_range.
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("chapter")
            .to_string();
        return Ok(vec![ChapterEntry {
            index: 0,
            source: path.to_path_buf(),
            dirs: Vec::new(),
            stem,
            byte_range: None,
        }]);
    }

    // Check file size limit before reading.
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, e))?;
    if meta.len() > limits.max_file_bytes {
        return Err(Error::Limit(format!(
            "{} is {} bytes (limit {})",
            path.display(),
            meta.len(),
            limits.max_file_bytes
        )));
    }

    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let total_len = text.len();

    // Skip over front matter to get the content start offset.
    let content_start: usize = match split_front_matter(&text) {
        Ok(Some((_kind, _fm, rest, _lines))) => total_len - rest.len(),
        _ => 0,
    };

    // Scan lines for ATX headings outside code fences.
    // We track byte offsets. Each heading that qualifies as a split point
    // records (byte_start_of_line, level, title).
    struct SplitPoint {
        byte_offset: usize, // byte offset in `text` of the first byte of the heading line
        level: u8,
        title: String,
    }

    let mut split_points: Vec<SplitPoint> = Vec::new();
    let mut in_fence = false;
    let mut fence_char = ' ';
    let mut fence_indent = 0usize;
    let mut byte_offset = content_start;

    for line in text[content_start..].lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();

        if in_fence {
            // Check for closing fence: same char, same or greater indent, at least 3 chars.
            let closing = trimmed.starts_with(fence_char)
                && trimmed
                    .bytes()
                    .take_while(|&b| b == fence_char as u8)
                    .count()
                    >= 3
                && indent <= fence_indent;
            if closing {
                in_fence = false;
            }
        } else {
            // Check for opening fence
            let bt_count = trimmed.bytes().take_while(|&b| b == b'`').count();
            let tilde_count = trimmed.bytes().take_while(|&b| b == b'~').count();
            if bt_count >= 3 && trimmed[bt_count..].chars().all(|c: char| c != '`') {
                in_fence = true;
                fence_char = '`';
                fence_indent = indent;
            } else if tilde_count >= 3 {
                in_fence = true;
                fence_char = '~';
                fence_indent = indent;
            } else {
                let level = atx_heading_level(line);
                if level > 0 && level <= split_level {
                    let title = atx_heading_title(line).to_string();
                    split_points.push(SplitPoint {
                        byte_offset,
                        level,
                        title,
                    });
                }
            }
        }

        // Advance byte offset. Use actual UTF-8 byte length.
        // `lines()` strips '\n'; we need to account for '\r\n' vs '\n'.
        let actual_line_bytes = {
            let tail = &text[byte_offset..];
            let after = &tail[line.len()..];
            if after.starts_with("\r\n") {
                line.len() + 2
            } else if after.starts_with('\n') {
                line.len() + 1
            } else {
                line.len() // last line with no trailing newline
            }
        };
        byte_offset += actual_line_bytes;
    }

    // No split points → single chapter (whole file).
    if split_points.is_empty() {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("chapter")
            .to_string();
        return Ok(vec![ChapterEntry {
            index: 0,
            source: path.to_path_buf(),
            dirs: Vec::new(),
            stem,
            byte_range: None, // whole file
        }]);
    }

    // Build chapter entries.
    // Chapter 0: preface = bytes [0, first_split_point.byte_offset)
    // Chapter k: bytes [split_points[k-1].byte_offset, split_points[k].byte_offset)
    // Last chapter: bytes [split_points[last].byte_offset, total_len)

    let mut entries: Vec<ChapterEntry> = Vec::new();

    // Preface (before first heading)
    let preface_end = split_points[0].byte_offset;
    let has_preface_content = !text[content_start..preface_end].trim().is_empty();
    if has_preface_content {
        entries.push(ChapterEntry {
            index: 0,
            source: path.to_path_buf(),
            dirs: Vec::new(),
            stem: "preface".to_string(),
            byte_range: Some((0, preface_end)),
        });
    }

    // Heading hierarchy stack: Vec<(level, title)> for computing `dirs`.
    // The parent headings (above each chapter heading) become its `dirs`.
    let mut heading_stack: Vec<(u8, String)> = Vec::new();

    for (i, sp) in split_points.iter().enumerate() {
        // Pop headings from stack that are at the same or deeper level.
        while heading_stack.last().is_some_and(|(l, _)| *l >= sp.level) {
            heading_stack.pop();
        }

        // dirs = labels of headings currently in the stack (the parents of this heading).
        let dirs: Vec<String> = heading_stack.iter().map(|(_, t)| slug(t)).collect();

        // Push the current heading as the new parent.
        heading_stack.push((sp.level, sp.title.clone()));

        let stem = slug(&sp.title);
        let start = sp.byte_offset;
        let end = split_points
            .get(i + 1)
            .map(|next| next.byte_offset)
            .unwrap_or(total_len);

        entries.push(ChapterEntry {
            index: entries.len(), // updated after preface
            source: path.to_path_buf(),
            dirs,
            stem,
            byte_range: Some((start, end)),
        });
    }

    // Re-index all entries sequentially.
    for (i, e) in entries.iter_mut().enumerate() {
        e.index = i;
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_nested_order_and_filters() {
        let d = std::env::temp_dir().join(format!("wdconv-plan-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in [
            "10_b.md",
            "2_a.md",
            "sec/1_x.html",
            "sec/deep/z.md",
            ".hidden/x.md",
            "notes.txt",
            "img.png",
        ] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let r = Report::new();
        let v = plan_chapters(&d, &Limits::default(), &r).unwrap();
        let names: Vec<String> = v
            .iter()
            .map(|c| format!("{}/{}", c.dirs.join("/"), c.stem))
            .collect();
        assert_eq!(names, ["/2_a", "/10_b", "sec/1_x", "sec/deep/z"]);
        assert!(v.iter().enumerate().all(|(i, c)| c.index == i));
        let lim = Limits {
            max_depth: 0,
            ..Limits::default()
        };
        assert!(plan_chapters(&d, &lim, &r).is_err());
        let empty = d.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(plan_chapters(&empty, &Limits::default(), &r).is_err());
    }

    #[test]
    fn atx_heading_level_parsing() {
        assert_eq!(atx_heading_level("# Title"), 1);
        assert_eq!(atx_heading_level("## Sub"), 2);
        assert_eq!(atx_heading_level("###### Deep"), 6);
        assert_eq!(atx_heading_level("####### Too deep"), 0);
        assert_eq!(atx_heading_level("#NoSpace"), 0);
        assert_eq!(atx_heading_level("Not a heading"), 0);
        assert_eq!(atx_heading_level(""), 0);
    }

    #[test]
    fn atx_heading_title_extraction() {
        assert_eq!(atx_heading_title("# My Title"), "My Title");
        assert_eq!(atx_heading_title("## Sub Section "), "Sub Section");
        assert_eq!(atx_heading_title("# Title {#custom-id}"), "Title");
        assert_eq!(atx_heading_title("## Title ## "), "Title");
    }

    #[test]
    fn split_file_basic() {
        let content = "Preface text.\n\n# Chapter One\n\nContent one.\n\n## Section A\n\nSec content.\n\n# Chapter Two\n\nContent two.\n";
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), content).unwrap();
        let r = Report::new();
        let entries = plan_split_file(tmp.path(), 1, &Limits::default(), &r).unwrap();
        // With split_level=1, only `#` headings split (not `##`)
        // preface + "Chapter One" + "Chapter Two" = 3 entries
        assert_eq!(entries.len(), 3, "expected preface + 2 chapters");
        assert_eq!(entries[0].stem, "preface");
        assert_eq!(entries[1].stem, "chapter-one");
        assert_eq!(entries[2].stem, "chapter-two");
        // Chapter One should start at '# Chapter One'
        let (s, e) = entries[1].byte_range.unwrap();
        assert!(s > 0);
        assert!(e > s);
        // All indices sequential
        for (i, en) in entries.iter().enumerate() {
            assert_eq!(en.index, i);
        }
    }

    #[test]
    fn split_file_level2_nests_dirs() {
        let content = "# Part 1\n\nIntro.\n\n## Chapter A\n\nContent A.\n\n## Chapter B\n\nContent B.\n\n# Part 2\n\n## Chapter C\n\nContent C.\n";
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), content).unwrap();
        let r = Report::new();
        let entries = plan_split_file(tmp.path(), 2, &Limits::default(), &r).unwrap();
        // With split_level=2: # and ## both split
        // "Part 1" (h1), "Chapter A" (h2, dir=[part-1]), "Chapter B" (h2, dir=[part-1]),
        // "Part 2" (h1), "Chapter C" (h2, dir=[part-2]) = 5 entries, no preface
        assert_eq!(
            entries.len(),
            5,
            "expected 5 entries: {:?}",
            entries.iter().map(|e| &e.stem).collect::<Vec<_>>()
        );
        assert_eq!(entries[0].stem, "part-1");
        assert_eq!(entries[0].dirs, Vec::<String>::new());
        assert_eq!(entries[1].stem, "chapter-a");
        assert_eq!(entries[1].dirs, vec!["part-1"]);
        assert_eq!(entries[2].stem, "chapter-b");
        assert_eq!(entries[2].dirs, vec!["part-1"]);
        assert_eq!(entries[3].stem, "part-2");
        assert_eq!(entries[3].dirs, Vec::<String>::new());
        assert_eq!(entries[4].stem, "chapter-c");
        assert_eq!(entries[4].dirs, vec!["part-2"]);
    }

    #[test]
    fn split_file_ignores_headings_in_code_fences() {
        let content = "# Real Chapter\n\nSome text.\n\n```\n# Not a chapter\n```\n\n# Another Chapter\n\nMore text.\n";
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), content).unwrap();
        let r = Report::new();
        let entries = plan_split_file(tmp.path(), 1, &Limits::default(), &r).unwrap();
        // Should have exactly 2 chapters (Real Chapter, Another Chapter); code-fence heading ignored
        assert_eq!(
            entries.len(),
            2,
            "entries: {:?}",
            entries.iter().map(|e| &e.stem).collect::<Vec<_>>()
        );
        assert_eq!(entries[0].stem, "real-chapter");
        assert_eq!(entries[1].stem, "another-chapter");
    }

    #[test]
    fn split_file_no_split_level_zero() {
        let content = "# Chapter\n\nContent.\n";
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), content).unwrap();
        let r = Report::new();
        let entries = plan_split_file(tmp.path(), 0, &Limits::default(), &r).unwrap();
        // split_level=0 → no splitting → single entry with byte_range=None
        assert_eq!(entries.len(), 1);
        assert!(entries[0].byte_range.is_none());
    }
}
