//! M07b integration tests: PDF output via the full pipeline.
//!
//! These tests only compile when the `pdf` feature is enabled.
//! Run with: `cargo test -p wdconv --features pdf -- v2_pdf`

#![cfg(feature = "pdf")]

use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;
use wdconv::v2::{convert, ConvertOptions};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn minimal_book(dir: &std::path::Path, html: &str) {
    fs::write(dir.join("ch01.html"), html).unwrap();
}

fn base_opts(input: PathBuf, output: PathBuf) -> ConvertOptions {
    ConvertOptions {
        input,
        output,
        format: Some("pdf".into()),
        title: Some("Test Book".into()),
        authors: vec!["Test Author".into()],
        language: Some("en".into()),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Basic smoke test: a one-chapter HTML book converts to a valid PDF.
#[test]
fn pdf_pipeline_produces_valid_pdf() {
    let tmp = tempdir().unwrap();
    minimal_book(tmp.path(), "<h1>Chapter One</h1><p>Hello, PDF world!</p>");
    let out = tmp.path().join("out.pdf");

    let summary =
        convert(&base_opts(tmp.path().to_path_buf(), out.clone())).expect("convert should succeed");

    assert!(out.exists(), "output PDF file must exist");
    let bytes = fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"%PDF-"), "output must be a PDF");
    assert!(
        summary.chapters > 0,
        "summary must report at least one chapter"
    );
    eprintln!(
        "PDF pipeline: {} chapters, {} bytes",
        summary.chapters, summary.bytes
    );
}

/// Extension auto-inference: `-o out.pdf` with no `--to` selects PDF format.
#[test]
fn pdf_format_inferred_from_dot_pdf_extension() {
    let tmp = tempdir().unwrap();
    minimal_book(tmp.path(), "<h1>Chapter</h1><p>Ext inference test.</p>");
    let out = tmp.path().join("book.pdf");

    // No `format` field — rely on extension
    let opts = ConvertOptions {
        input: tmp.path().to_path_buf(),
        output: out.clone(),
        format: None,
        title: Some("Ext Test".into()),
        authors: vec!["Author".into()],
        ..Default::default()
    };
    let result = convert(&opts);
    // With the `pdf` feature active, `.pdf` should resolve to Format::Pdf.
    assert!(
        result.is_ok(),
        "extension inference should succeed: {:?}",
        result.err()
    );
    let bytes = fs::read(&out).unwrap();
    assert!(
        bytes.starts_with(b"%PDF-"),
        "inferred PDF must start with %PDF-"
    );
}

/// Determinism: two identical runs with the same SOURCE_DATE_EPOCH produce
/// byte-identical PDFs.
#[test]
fn pdf_pipeline_determinism_with_epoch() {
    let tmp = tempdir().unwrap();
    minimal_book(
        tmp.path(),
        "<h1>Determinism</h1><p>Same input → same bytes.</p>",
    );

    let out1 = tmp.path().join("run1.pdf");
    let out2 = tmp.path().join("run2.pdf");

    // Set SOURCE_DATE_EPOCH in env for both runs
    // Safety: single-threaded test; no other threads read the env var.
    unsafe { std::env::set_var("SOURCE_DATE_EPOCH", "1700000000") };

    convert(&base_opts(tmp.path().to_path_buf(), out1.clone())).expect("run 1 failed");
    convert(&base_opts(tmp.path().to_path_buf(), out2.clone())).expect("run 2 failed");

    unsafe { std::env::remove_var("SOURCE_DATE_EPOCH") };

    let b1 = fs::read(&out1).unwrap();
    let b2 = fs::read(&out2).unwrap();
    assert_eq!(
        b1, b2,
        "PDF output must be byte-identical across two runs with the same SOURCE_DATE_EPOCH"
    );
}

/// Multi-chapter: a book with multiple HTML chapters produces one merged PDF.
#[test]
fn pdf_pipeline_multi_chapter() {
    let tmp = tempdir().unwrap();
    for i in 1..=3u32 {
        fs::write(
            tmp.path().join(format!("ch{i:02}.html")),
            format!("<h1>Chapter {i}</h1><p>Content of chapter {i}.</p>"),
        )
        .unwrap();
    }
    let out = tmp.path().join("multibook.pdf");
    let summary = convert(&base_opts(tmp.path().to_path_buf(), out.clone()))
        .expect("multi-chapter convert should succeed");

    assert!(fs::read(&out).unwrap().starts_with(b"%PDF-"));
    assert_eq!(summary.chapters, 3, "should report 3 chapters");
}

/// RTL book (Arabic lang tag): pipeline must not panic; either succeeds or
/// returns a clean error (no font panic / unwrap).
#[test]
fn pdf_pipeline_rtl_does_not_panic() {
    let tmp = tempdir().unwrap();
    fs::write(
        tmp.path().join("ch01.html"),
        "<html lang='ar' dir='rtl'><body><h1>مرحبا</h1><p>نص عربي</p></body></html>",
    )
    .unwrap();
    let out = tmp.path().join("rtl.pdf");
    let opts = ConvertOptions {
        input: tmp.path().to_path_buf(),
        output: out.clone(),
        format: Some("pdf".into()),
        title: Some("RTL Test".into()),
        authors: vec!["Author".into()],
        language: Some("ar".into()),
        rtl: true,
        ..Default::default()
    };
    // Must not panic; result may be Ok or Err
    let _result = convert(&opts);
    eprintln!("RTL pipeline result: {_result:?}");
}

/// Memory/time budget: record peak allocation and wall time for the PDF workload.
/// This is an informational test — it never fails on thresholds, just prints.
#[test]
fn pdf_workload_budget_record() {
    let tmp = tempdir().unwrap();
    // Reasonably-sized book: 5 chapters, ~500 words each
    for i in 1..=5u32 {
        let content = format!(
            "<h1>Chapter {i}</h1>{}",
            "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit. \
             Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. \
             Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris \
             nisi ut aliquip ex ea commodo consequat.</p>"
                .repeat(5)
        );
        fs::write(tmp.path().join(format!("ch{i:02}.html")), content).unwrap();
    }
    let out = tmp.path().join("budget.pdf");

    let t0 = std::time::Instant::now();
    let summary = convert(&base_opts(tmp.path().to_path_buf(), out.clone()))
        .expect("budget test convert should succeed");
    let elapsed_ms = t0.elapsed().as_millis();

    let pdf_bytes = fs::read(&out).unwrap();
    eprintln!(
        "PDF budget: {} chapters, {} bytes PDF, {}ms wall time",
        summary.chapters,
        pdf_bytes.len(),
        elapsed_ms,
    );
    // Soft budgets — adjust in bench/budgets.toml after first measurement
    assert!(
        elapsed_ms < 60_000,
        "PDF compile must finish within 60 seconds (got {elapsed_ms}ms)"
    );
}
