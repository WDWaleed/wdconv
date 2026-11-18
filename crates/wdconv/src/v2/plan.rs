use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use wdconv_core::text::natural_cmp;
use wdconv_core::{ChapterEntry, Error, Limits, Report, Result};

pub const SOURCE_EXTS: &[&str] = &["md", "markdown", "html", "htm", "xhtml", "json", "pandoc"];

fn is_source(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| SOURCE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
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
        let stem = root.file_stem().and_then(|s| s.to_str()).unwrap_or("chapter").to_string();
        return Ok(vec![ChapterEntry { index: 0, source: root.to_path_buf(), dirs: Vec::new(), stem }]);
    }
    let mut found: Vec<(Vec<String>, PathBuf)> = Vec::new();
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(root.to_path_buf(), Vec::new())];
    while let Some((dir, rel)) = stack.pop() {
        if rel.len() > limits.max_depth {
            return Err(Error::Limit(format!("directory nesting deeper than {} at {}", limits.max_depth, dir.display())));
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
                report.warn("symlink-skipped", &path.display().to_string(), "symbolic links are not followed");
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
                    return Err(Error::Limit(format!("more than {} source files", limits.max_files)));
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
            let stem = Path::new(&file).file_stem().and_then(|s| s.to_str()).unwrap_or("chapter").to_string();
            ChapterEntry { index, source, dirs, stem }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_nested_order_and_filters() {
        let d = std::env::temp_dir().join(format!("wdconv-plan-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["10_b.md", "2_a.md", "sec/1_x.html", "sec/deep/z.md", ".hidden/x.md", "notes.txt", "img.png"] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let r = Report::new();
        let v = plan_chapters(&d, &Limits::default(), &r).unwrap();
        let names: Vec<String> = v.iter().map(|c| format!("{}/{}", c.dirs.join("/"), c.stem)).collect();
        assert_eq!(names, ["/2_a", "/10_b", "sec/1_x", "sec/deep/z"]);
        assert!(v.iter().enumerate().all(|(i, c)| c.index == i));
        let lim = Limits { max_depth: 0, ..Limits::default() };
        assert!(plan_chapters(&d, &lim, &r).is_err());
        let empty = d.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(plan_chapters(&empty, &Limits::default(), &r).is_err());
    }
}
