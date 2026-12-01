//! Readers: source text -> fallible IR event stream.
//!
//! Contract (S-10): a reader never panics on hostile input, never silently truncates (errors are
//! in-band `Err` items), applies the URL/raw-content policy before events leave the reader, and
//! resolves local images through the shared [`wdconv_assets::AssetStore`] with a root-confinement
//! check (S-16).

mod archive;
mod asciidoc;
mod attr;
mod citations;
mod common;
mod docx;
pub mod epub;
mod html;
mod ipynb;
mod markdown;
mod registry;
mod sub_super;
mod typst;

pub use asciidoc::{AsciiDocOptions, read_asciidoc, read_asciidoc_with_options};
pub use common::ReadCtx;
pub use docx::{DocxTrackedChanges, read_docx, read_docx_with_options};
pub use html::read_html;
pub use ipynb::{IpynbOptions, read_ipynb, read_ipynb_with_options};
pub use markdown::{read_markdown, split_front_matter};
pub use registry::{
    AsciiDocReader, HtmlReader, IpynbReader, MarkdownReader, Reader, ReaderRegistry, TypstReader,
};
pub use typst::read_typst;
