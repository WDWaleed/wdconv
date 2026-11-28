//! Shared vocabulary for every wdconv crate: errors, diagnostics, limits, metadata and
//! the small text utilities (natural sort, XML escaping, timestamps) that must behave
//! identically in every reader and writer.

pub mod error;
pub mod front_matter;
pub mod model;
pub mod report;
pub mod text;

pub use error::{Error, Result};
pub use front_matter::{
    FrontMatter, FrontMatterError, FrontMatterKind, FrontMatterValue, extract_first_markdown_h1,
    parse_front_matter, resolve_chapter_language, resolve_chapter_title, split_front_matter,
};
pub use model::{ChapterEntry, Direction, Limits, Metadata, RawPolicy};
pub use report::{Diagnostic, Report, Severity};
