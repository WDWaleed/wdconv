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
//! 3. **Folder adapter**: Directory scanning, planning, and conversion via [`convert_dir`] or [`build_book`].

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod error;
pub mod model;
pub mod options;
pub mod report;

pub use error::Error;
pub use model::{
    Asset, AssetRef, Book, Chapter, ChapterId, ChapterKind, CustomMeta, Metadata, SourceFile,
    SourceNode, TocEntry,
};
pub use options::{ConvertOptions, ConvertOptionsBuilder, Direction, SectionPages};
pub use report::{Report, Warning, WarningKind};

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
    // Pipeline implementation will be added in subsequent milestones.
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

/// Packages a [`Book`] data structure into an EPUB written to `out`.
///
/// # Errors
///
/// Returns [`Error`] if book validation fails or if writing to the output stream fails.
pub fn write_epub<W: Write + Seek>(_book: &Book, _out: W) -> Result<(), Error> {
    Ok(())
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
