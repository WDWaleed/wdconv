use std::io::{Seek, Write};
use wdconv_core::{ChapterEntry, Metadata, Result};
use wdconv_ir::ReadOutput;

/// `Write + Seek` as one object-safe trait (zip needs both).
pub trait WriteSeek: Write + Seek {}
impl<T: Write + Seek> WriteSeek for T {}

/// The planned publication: metadata plus the ordered chapter list. No content is loaded.
#[derive(Debug, Clone)]
pub struct BookPlan {
    pub meta: Metadata,
    pub chapters: Vec<ChapterEntry>,
}

/// Lazy, pull-based chapter access. The provider reads the source, builds a per-chapter arena,
/// runs the reader (and any filters) and hands the resulting stream to `f`. When `f` returns, the
/// arena and the source text are dropped — this is what bounds memory (I-3).
///
/// `ReadOutput::meta.title` is always filled in by the provider (front matter, first heading, or
/// the humanized file stem).
pub trait ChapterProvider {
    fn with_chapter(&self, entry: &ChapterEntry, f: &mut dyn for<'x> FnMut(ReadOutput<'x>) -> Result<()>) -> Result<()>;
}

#[derive(Debug, Clone, Default)]
pub struct WriteSummary {
    pub chapters: usize,
    pub assets: usize,
    pub bytes: u64,
}
