//! # wdconv
//!
//! A reusable Rust library for compiling structured documents into cleanly formatted,
//! standard-compliant EPUB 3.3 publications with an automatically generated, properly nested
//! Table of Contents.
//!
//! ## Public Architecture
//!
//! The library is organized into three usable layers:
//!
//! 1. **Packager**: Programmatic packaging of a [`Book`] into a stream via [`write_epub`].
//! 2. **Content pipeline**: Document parsing, sanitization, and asset extraction.
//! 3. **Folder adapter**: Directory scanning, planning, and conversion via [`convert_dir`], [`build_book`], or [`plan_dir`].

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod convert;
pub mod epub;
pub mod error;
pub mod model;
pub mod options;
pub mod plan;
pub mod report;
pub mod scan;
pub mod util;
pub mod xhtml;

pub use convert::ConvertedDoc;
pub use epub::template::{DEFAULT_CSS, render_chapter_document, render_section_page};
pub use epub::validate_book;
pub use error::Error;
pub use model::{
    Asset, AssetRef, Book, Chapter, ChapterId, ChapterKind, CustomMeta, EmbeddedAsset, Metadata,
    SourceFile, SourceNode, TocEntry,
};
pub use options::{ConvertOptions, ConvertOptionsBuilder, Direction, SectionPages};
pub use plan::{Plan, PlanEntry, create_plan};
pub use report::{Report, Warning, WarningKind};
pub use scan::{SourceTree, scan_dir};
pub use xhtml::{SanitizeOptions, SanitizedDocument, extract_chapter_title, sanitize_html};

use std::io::{Seek, Write};
use std::path::Path;

/// Compiles an input directory of documents into an EPUB file at the specified output path.
///
/// # Errors
///
/// Returns [`Error`] if directory scanning, document conversion, or EPUB packaging fails.
pub fn convert_dir(
    _input: impl AsRef<Path>,
    _output: impl AsRef<Path>,
    _options: &ConvertOptions,
) -> Result<Report, Error> {
    // Pipeline implementation will be completed in M2/M3.
    Ok(Report::default())
}

/// Builds an in-memory [`Book`] representation from an input folder without packaging.
///
/// # Errors
///
/// Returns [`Error`] if scanning or document conversion fails.
pub fn build_book(
    _input: impl AsRef<Path>,
    _options: &ConvertOptions,
) -> Result<(Book, Report), Error> {
    Ok((Book::default(), Report::default()))
}

/// Plans an EPUB conversion from an input folder, returning the planned structure and TOC.
///
/// # Errors
///
/// Returns [`Error`] if scanning or planning fails.
pub fn plan_dir(input: impl AsRef<Path>, options: &ConvertOptions) -> Result<Plan, Error> {
    let mut report = Report::new();
    let tree = scan_dir(input, options, &mut report)?;
    create_plan(&tree, options, &mut report)
}

/// Plans an EPUB conversion from an input folder, returning both the planned structure and diagnostic report.
///
/// # Errors
///
/// Returns [`Error`] if scanning or planning fails.
pub fn plan_dir_with_report(
    input: impl AsRef<Path>,
    options: &ConvertOptions,
) -> Result<(Plan, Report), Error> {
    let mut report = Report::new();
    let tree = scan_dir(input, options, &mut report)?;
    let plan = create_plan(&tree, options, &mut report)?;
    Ok((plan, report))
}

/// Packages a [`Book`] data structure into an EPUB written to `out`.
///
/// # Errors
///
/// Returns [`Error`] if book validation fails or if writing to the output stream fails.
pub fn write_epub<W: Write + Seek>(book: &Book, out: W) -> Result<(), Error> {
    epub::write_epub(book, out)
}

/// Returns the library version string.
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_library_version() {
        assert_eq!(version(), "0.1.0-alpha.1");
    }

    #[test]
    fn test_public_api_types() {
        let opts = ConvertOptions::builder()
            .title("Title")
            .author("Author")
            .build()
            .expect("valid options");

        assert_eq!(opts.title, "Title");
        assert_eq!(opts.authors, vec!["Author"]);

        let report = Report::default();
        assert_eq!(report.chapters, 0);
        assert!(!report.has_warnings());
    }
}
