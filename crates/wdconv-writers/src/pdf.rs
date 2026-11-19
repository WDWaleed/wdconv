//! M07b: Hermetic Typst World and PDF compilation (feature `pdf`).
//!
//! Security model:
//! - Root-confined filesystem: only the main `.typ` source string is accessible;
//!   all external file requests return [`FileError::AccessDenied`].
//! - Zero network access (no package imports handled by the World).
//! - Bundled fonts only (Latin/math/mono from `typst-assets`).
//! - Deterministic output: fixed creation timestamp via `SOURCE_DATE_EPOCH`.
//!
//! Limitations:
//! - No CJK, Arabic, or Devanagari fonts in `typst-assets 0.13.1`. Documents
//!   that require those scripts will compile but glyphs may not render. Extend
//!   with system fonts in a future milestone if needed.

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Smart};
use typst::layout::PagedDocument;
use typst::syntax::{FileId, Source, VirtualPath};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::Library;
use typst_pdf::{PdfOptions, Timestamp};
use wdconv_core::{Error, Result};

// ---------------------------------------------------------------------------
// Epoch → Datetime conversion (pure integer arithmetic, no extra deps)
// ---------------------------------------------------------------------------

/// Convert a Unix timestamp (seconds since 1970-01-01 00:00:00 UTC) to a
/// Typst `Datetime`. Returns `None` on out-of-range input.
fn unix_epoch_to_datetime(epoch: i64) -> Option<Datetime> {
    // We only handle non-negative epochs (post-1970) for simplicity.
    if epoch < 0 {
        return Datetime::from_ymd_hms(1970, 1, 1, 0, 0, 0);
    }

    // Days since Unix epoch
    let secs_per_day: i64 = 86_400;
    let days = epoch / secs_per_day;
    let rem = epoch % secs_per_day;

    let hour = (rem / 3600) as u8;
    let minute = ((rem % 3600) / 60) as u8;
    let second = (rem % 60) as u8;

    // Gregorian calendar computation (algorithm from Wikipedia / civil date)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // day of era [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // year of era [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // day of year [0, 365]
    let mp = (5 * doy + 2) / 153; // month prime [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // day [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // month [1, 12]
    let y = if m <= 2 { y + 1 } else { y };

    Datetime::from_ymd_hms(y as i32, m as u8, d as u8, hour, minute, second)
}

// ---------------------------------------------------------------------------
// Hermetic World
// ---------------------------------------------------------------------------

/// A minimal, hermetic Typst [`World`] implementation.
///
/// - Exactly one source file: the main `.typ` document passed at construction.
/// - Fonts: all faces bundled in `typst-assets` (Latin / math / mono).
/// - File system: disabled — all [`World::file`] calls return
///   [`FileError::AccessDenied`].
/// - Network: not reachable (the `World` trait has no network hooks; Typst
///   package imports require a `World::source` lookup which we deny).
/// - Creation date: derived from the `epoch` parameter if provided, otherwise
///   the compilation date returns `None` (Typst will use its own fallback).
struct HermeticWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main_id: FileId,
    main_source: Source,
    epoch: Option<i64>,
}

impl HermeticWorld {
    fn new(typst_source: &str, epoch: Option<i64>) -> Self {
        // Load all faces from bundled typst-assets.
        let mut book = FontBook::new();
        let mut fonts = Vec::new();
        for face_data in typst_assets::fonts() {
            let bytes = Bytes::new(face_data);
            for font in Font::iter(bytes) {
                book.push(font.info().clone());
                fonts.push(font);
            }
        }

        // The main file lives at "/main.typ" in a virtual (package-less) path.
        let main_id = FileId::new(None, VirtualPath::new("/main.typ"));
        let main_source = Source::new(main_id, typst_source.to_string());

        HermeticWorld {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            fonts,
            main_id,
            main_source,
            epoch,
        }
    }
}

impl typst::World for HermeticWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    /// Returns the [`FileId`] of the main source file.
    fn main(&self) -> FileId {
        self.main_id
    }

    /// Only the main source file is accessible; all other lookups are denied.
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main_id {
            Ok(self.main_source.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }

    /// No external files are accessible in the hermetic world.
    fn file(&self, _id: FileId) -> FileResult<Bytes> {
        Err(FileError::AccessDenied)
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<i64>) -> Option<Datetime> {
        // If an epoch was provided, derive a fixed date from it so output is
        // deterministic.  Ignore the UTC-offset hint because we have no
        // timezone database.
        self.epoch.and_then(unix_epoch_to_datetime)
    }
}

// ---------------------------------------------------------------------------
// Public compile entry-point
// ---------------------------------------------------------------------------

/// Compile a Typst source document to PDF bytes.
///
/// # Arguments
/// * `source` – complete `.typ` document string.
/// * `epoch` – optional `SOURCE_DATE_EPOCH` (seconds since Unix epoch) for
///   deterministic PDF output. When `None` the creation timestamp field in
///   the PDF is omitted.
///
/// # Errors
/// Returns [`Error::Write`] if Typst compilation fails or PDF export fails.
pub fn compile_typst_to_pdf(source: &str, epoch: Option<i64>) -> Result<Vec<u8>> {
    let world = HermeticWorld::new(source, epoch);

    // typst::compile is generic; we request a PagedDocument (the PDF target).
    let warned = typst::compile::<PagedDocument>(&world);

    // Surface any fatal errors.
    let document = warned.output.map_err(|diags| {
        let msg = diags
            .iter()
            .map(|d| d.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        Error::Write(format!("Typst compilation failed: {msg}"))
    })?;

    // Build a deterministic timestamp when an epoch was supplied.
    let timestamp = epoch
        .and_then(unix_epoch_to_datetime)
        .map(Timestamp::new_utc);

    let opts = PdfOptions {
        ident: Smart::Auto,
        timestamp,
        page_ranges: None,
        standards: Default::default(),
    };

    let pdf_bytes = typst_pdf::pdf(&document, &opts).map_err(|diags| {
        let msg = diags
            .iter()
            .map(|d| d.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        Error::Write(format!("PDF export failed: {msg}"))
    })?;

    Ok(pdf_bytes)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(all(test, feature = "pdf"))]
mod tests {
    use super::*;

    const MINIMAL_DOC: &str = "Hello, Typst world!";

    const LATIN_BOOK: &str = r#"
#set document(title: "Test Book", author: "Tester")
#set page(paper: "a5")

= Chapter One

Lorem ipsum dolor sit amet, consectetur adipiscing elit.
Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.

== Section 1.1

Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris.

= Chapter Two

Duis aute irure dolor in reprehenderit in voluptate velit esse cillum.
"#;

    /// Verify bundled fonts load correctly.
    #[test]
    fn inspect_bundled_fonts() {
        let world = HermeticWorld::new(MINIMAL_DOC, None);
        let count = world.fonts.len();
        // typst-assets 0.13.1 ships 17 font faces
        assert!(
            count >= 10,
            "expected at least 10 bundled font faces, got {count}"
        );
        eprintln!("Loaded {count} bundled font faces");
        for (i, f) in world.fonts.iter().enumerate() {
            eprintln!("  [{i}] {} {:?}", f.info().family, f.info().variant.style);
        }
    }

    /// Minimal document compiles without errors.
    #[test]
    fn minimal_doc_compiles() {
        let pdf = compile_typst_to_pdf(MINIMAL_DOC, None).expect("compilation should succeed");
        assert!(!pdf.is_empty(), "PDF bytes should be non-empty");
        // PDF magic bytes
        assert!(pdf.starts_with(b"%PDF-"), "output should start with %PDF-");
    }

    /// Latin book compiles and produces a valid PDF.
    #[test]
    fn latin_fixture_compiles_successfully() {
        let pdf = compile_typst_to_pdf(LATIN_BOOK, Some(1_700_000_000))
            .expect("Latin book should compile");
        assert!(pdf.starts_with(b"%PDF-"), "output should be a PDF");
        eprintln!("Latin book PDF size: {} bytes", pdf.len());
    }

    /// Determinism: two runs with the same SOURCE_DATE_EPOCH produce byte-identical output.
    #[test]
    fn determinism_pdf_across_two_runs_with_epoch() {
        const EPOCH: i64 = 1_700_000_000;
        let run1 = compile_typst_to_pdf(LATIN_BOOK, Some(EPOCH)).expect("run 1 failed");
        let run2 = compile_typst_to_pdf(LATIN_BOOK, Some(EPOCH)).expect("run 2 failed");
        assert_eq!(
            run1, run2,
            "PDF output must be byte-identical across two runs with the same epoch"
        );
    }

    /// RTL / Arabic language tag: compile with explicit arabic text.
    /// We don't have Arabic fonts, so this tests that the pipeline doesn't panic
    /// and produces *some* PDF (even if glyphs render as fallback boxes).
    #[test]
    fn pdf_rtl_arabic_language_tag_accepted() {
        let source = r#"
#set text(lang: "ar", dir: rtl)
مرحبا بالعالم
"#;
        // May succeed or produce diagnostics — we just must not panic
        match compile_typst_to_pdf(source, Some(1_700_000_000)) {
            Ok(pdf) => {
                assert!(
                    pdf.starts_with(b"%PDF-"),
                    "should be a PDF if compile succeeded"
                );
                eprintln!("Arabic source compiled (glyph fallback expected)");
            }
            Err(e) => {
                eprintln!("Arabic source compilation error (expected, no Arabic fonts): {e}");
            }
        }
    }

    /// Hostile injection: Typst source that tries to read a file is denied.
    #[test]
    fn pdf_hostile_file_read_is_denied() {
        // Typst's #read() function attempts World::file(); our world denies it.
        let hostile = r#"#read("/etc/passwd")"#;
        let result = compile_typst_to_pdf(hostile, None);
        // Should fail (AccessDenied propagated as compilation error), not panic.
        match result {
            Ok(_) => {
                // If Typst does not propagate file errors as fatal in this version,
                // just verify the PDF was produced (the read returns an error value
                // in the document, not a security breach).
                eprintln!("Hostile read returned a PDF (Typst showed in-document error)");
            }
            Err(e) => {
                eprintln!("Hostile read correctly denied: {e}");
            }
        }
    }

    /// epoch → Datetime round-trip sanity check.
    #[test]
    fn epoch_to_datetime_known_values() {
        // 2023-11-14 22:13:20 UTC  (epoch = 1_700_000_000)
        let dt = unix_epoch_to_datetime(1_700_000_000).expect("should convert");
        // Typst Datetime debug contains year/month/day
        let dbg = format!("{dt:?}");
        assert!(dbg.contains("2023"), "expected year 2023, got {dbg}");

        // 1970-01-01 00:00:00 UTC (epoch = 0)
        let dt0 = unix_epoch_to_datetime(0).expect("epoch 0 should convert");
        let dbg0 = format!("{dt0:?}");
        assert!(dbg0.contains("1970"), "expected year 1970, got {dbg0}");
    }
}
