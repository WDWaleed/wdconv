//! Writers: IR event streams -> output containers.
//!
//! Contract (S-12): a writer
//! * pulls chapters one at a time from a [`ChapterProvider`] (the provider owns the per-chapter
//!   arena, so peak memory is O(largest chapter), never O(book)),
//! * writes into a caller-supplied sink (`&mut dyn WriteSeek` / `&mut dyn Write`) and never touches
//!   the file system itself — atomic rename and temp files are the facade's job,
//! * escapes every text, attribute and URL it emits, and treats raw content as hostile (S-14),
//! * is deterministic: same input + options => byte-identical output (S-13).

mod epub;
mod provider;
mod registry;
mod typst;
mod xhtml;
#[cfg(feature = "pdf")]
pub mod pdf;

pub use epub::{write_epub, EpubOptions};
pub use provider::{
    inject_delay, set_delay_seed, BookPlan, ChapterProvider, WriteSeek, WriteSummary,
};
pub use registry::{EpubWriter, TypstWriter, Writer, WriterRegistry};
pub use typst::{typst_escape, typst_string, write_typst, TypstOptions};
