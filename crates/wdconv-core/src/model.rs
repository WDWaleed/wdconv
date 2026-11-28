use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

/// Book-level metadata. Per-chapter front matter never overrides these fields
/// (precedence: CLI > wdconv.toml > defaults); it only sets the chapter's own title.
#[derive(Debug, Clone)]
pub struct Metadata {
    pub title: String,
    pub authors: Vec<String>,
    pub language: String,
    pub identifier: Option<String>,
    pub direction: Direction,
    /// ISO-8601 UTC timestamp for `dcterms:modified`; `None` = derive from
    /// `SOURCE_DATE_EPOCH` or the system clock.
    pub modified: Option<String>,
}

impl Default for Metadata {
    fn default() -> Self {
        Metadata {
            title: "Untitled".into(),
            authors: Vec::new(),
            language: "en".into(),
            identifier: None,
            direction: Direction::Ltr,
            modified: None,
        }
    }
}

/// Policy for raw (format-specific) content found in sources, e.g. inline HTML in Markdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RawPolicy {
    /// Drop raw content and emit a diagnostic. Safe default for untrusted input.
    #[default]
    Strip,
    /// Emit the raw text as visible, escaped text.
    Escape,
    /// Pass through only if the target format can verify it is well formed.
    Allow,
}

/// Resource limits that apply to every reader (S-16).
#[derive(Debug, Clone)]
pub struct Limits {
    pub max_depth: usize,
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_image_bytes: u64,
    pub max_nesting: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_depth: 16,
            max_files: 20_000,
            max_file_bytes: 64 * 1024 * 1024,
            max_image_bytes: 32 * 1024 * 1024,
            max_nesting: 256,
        }
    }
}

/// One chapter discovered by the planner. Cheap: no content is loaded.
#[derive(Debug, Clone)]
pub struct ChapterEntry {
    pub index: usize,
    pub source: PathBuf,
    /// Directory components below the input root; these become TOC parents.
    pub dirs: Vec<String>,
    pub stem: String,
    /// For split single-file mode: the byte range `[start, end)` within `source`
    /// that belongs to this chapter. `None` means "read the whole file".
    pub byte_range: Option<(usize, usize)>,
}
