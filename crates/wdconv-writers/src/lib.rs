//! Writers: IR event streams -> output containers.
//!
//! Contract (S-12): a writer
//! * pulls chapters one at a time from a [`ChapterProvider`] (the provider owns the per-chapter
//!   arena, so peak memory is O(largest chapter), never O(book)),
//! * writes into a caller-supplied sink (`&mut dyn WriteSeek` / `&mut dyn Write`) and never touches
//!   the file system itself — atomic rename and temp files are the facade's job,
//! * escapes every text, attribute and URL it emits, and treats raw content as hostile (S-14),
//! * is deterministic: same input + options => byte-identical output (S-13).

mod docx;
mod epub;
pub mod highlight;
pub mod html;
pub mod latex;
pub mod markdown;
#[cfg(feature = "pdf")]
pub mod pdf;
mod provider;
mod registry;
mod typst;
mod xhtml;

pub use docx::{DocxOptions, write_docx};
pub use epub::{EpubOptions, write_epub};
pub use highlight::{DEFAULT_HIGHLIGHT_THEME, MAX_HIGHLIGHT_BYTES, highlight_code, highlight_css};
pub use html::{HtmlOptions, write_docsite, write_single_html};
pub use latex::{LatexOptions, latex_escape, write_latex};
pub use markdown::{
    MARKDOWN_LOSSY_NODES, MarkdownLossyNode, MarkdownOptions, markdown_lossy_node_list,
    write_markdown,
};
pub use provider::{
    BookPlan, ChapterProvider, WriteSeek, WriteSummary, inject_delay, set_delay_seed,
};
pub use registry::{
    DocsiteWriter, DocxWriter, EpubWriter, LatexWriter, MarkdownWriter, SingleHtmlWriter,
    TypstWriter, Writer, WriterRegistry,
};
pub use typst::{TypstOptions, typst_escape, typst_string, write_typst};
