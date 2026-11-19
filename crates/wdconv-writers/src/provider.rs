use std::io::{Seek, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use wdconv_core::{ChapterEntry, Metadata, Result};
use wdconv_ir::ReadOutput;

static DELAY_SEED: AtomicUsize = AtomicUsize::new(0);

/// Set randomized delay seed for loom-style delay injection testing.
/// When seed is 0 (default), no delay is injected.
pub fn set_delay_seed(seed: usize) {
    DELAY_SEED.store(seed, Ordering::SeqCst);
}

/// Inject jitter/delay in worker thread if delay seed is set.
pub fn inject_delay(idx: usize) {
    let seed = DELAY_SEED.load(Ordering::Relaxed);
    if seed != 0 {
        let hash = (idx.wrapping_mul(2654435761) ^ seed.wrapping_mul(2246822519)) % 15;
        if hash > 0 {
            std::thread::sleep(std::time::Duration::from_millis(hash as u64));
        }
    }
}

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
pub trait ChapterProvider: Send + Sync {
    fn with_chapter(
        &self,
        entry: &ChapterEntry,
        f: &mut dyn for<'x> FnMut(ReadOutput<'x>) -> Result<()>,
    ) -> Result<()>;
}

#[derive(Debug, Clone, Default)]
pub struct WriteSummary {
    pub chapters: usize,
    pub assets: usize,
    pub bytes: u64,
}
