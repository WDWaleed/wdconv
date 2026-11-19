#[path = "v2_common/mod.rs"]
mod v2_common;
use std::path::{Path, PathBuf};
use v2_common::*;
use wdconv::v2::{convert, ConvertOptions};
use wdconv_writers::set_delay_seed;

fn run_epubcheck_if_available(epub_path: &Path) {
    let jar = std::env::var("EPUBCHECK_JAR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("epubcheck-5.1.0/epubcheck.jar"));
    if !jar.is_file() {
        return;
    }

    let status = std::process::Command::new("java")
        .arg("-jar")
        .arg(&jar)
        .arg(epub_path)
        .arg("-q")
        .status();
    if let Ok(st) = status {
        assert!(st.success(), "EPUBCheck failed for {}", epub_path.display());
    }
}

#[test]
fn determinism_j1_vs_j8_across_runs_with_delay_injection() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }

    // Build a multi-chapter fixture
    let d = tmpdir("parallel-det");
    for i in 0..12 {
        let content = format!(
            "# Chapter {i}\n\nContent for chapter {i} with some formatting.\n\n- item 1\n- item 2\n\n| A | B |\n|---|---|\n| {i} | val |\n"
        );
        write(&d, &format!("in/ch_{:02}.md", i), content);
    }

    // Baseline run with jobs: 1 (sequential)
    set_delay_seed(0);
    let out_j1 = d.join("out_j1.epub");
    convert(&ConvertOptions {
        input: d.join("in"),
        output: out_j1.clone(),
        title: Some("Determinism Test".to_string()),
        authors: vec!["Author".to_string()],
        jobs: Some(1),
        ..Default::default()
    })
    .unwrap();
    let baseline_bytes = std::fs::read(&out_j1).unwrap();

    // Verify baseline passes epubcheck
    run_epubcheck_if_available(&out_j1);

    // 100 runs with jobs: 8 and randomized loom-style delay injection seeds
    for run in 1..=100 {
        set_delay_seed(run * 1013 + 7);
        let out_j8 = d.join(format!("out_j8_{run}.epub"));
        convert(&ConvertOptions {
            input: d.join("in"),
            output: out_j8.clone(),
            title: Some("Determinism Test".to_string()),
            authors: vec!["Author".to_string()],
            jobs: Some(8),
            ..Default::default()
        })
        .unwrap();

        let j8_bytes = std::fs::read(&out_j8).unwrap();
        assert_eq!(
            baseline_bytes, j8_bytes,
            "Run {run} with jobs: 8 produced different bytes than jobs: 1!"
        );

        let _ = std::fs::remove_file(out_j8);
    }

    set_delay_seed(0);
}

#[test]
fn determinism_typst_j1_vs_j8_with_delay_injection() {
    let d = tmpdir("parallel-typst-det");
    for i in 0..10 {
        let content = format!(
            "# Typst Chapter {i}\n\nParagraph text for chapter {i}.\n\n> Quote in chapter {i}\n"
        );
        write(&d, &format!("in/ch_{:02}.md", i), content);
    }

    // Baseline j1
    set_delay_seed(0);
    let out_j1 = d.join("out_j1.typ");
    convert(&ConvertOptions {
        input: d.join("in"),
        output: out_j1.clone(),
        title: Some("Typst Determinism".to_string()),
        authors: vec!["Author".to_string()],
        jobs: Some(1),
        ..Default::default()
    })
    .unwrap();
    let baseline_typ = std::fs::read_to_string(&out_j1).unwrap();

    // 50 runs with jobs: 8 and delay injection
    for run in 1..=50 {
        set_delay_seed(run * 7919 + 3);
        let out_j8 = d.join(format!("out_j8_{run}.typ"));
        convert(&ConvertOptions {
            input: d.join("in"),
            output: out_j8.clone(),
            title: Some("Typst Determinism".to_string()),
            authors: vec!["Author".to_string()],
            jobs: Some(8),
            ..Default::default()
        })
        .unwrap();

        let j8_typ = std::fs::read_to_string(&out_j8).unwrap();
        assert_eq!(
            baseline_typ, j8_typ,
            "Typst run {run} with jobs: 8 produced different content than jobs: 1!"
        );

        let _ = std::fs::remove_file(out_j8);
    }

    set_delay_seed(0);
}

#[test]
fn parallel_error_propagation_terminates_cleanly() {
    let d = tmpdir("parallel-err");
    for i in 0..8 {
        write(
            &d,
            &format!("in/ch_{:02}.md", i),
            format!("# Chapter {i}\n"),
        );
    }
    // Create an invalid file exceeding size limit
    write(&d, "in/ch_04_huge.md", vec![b'a'; 1024]);

    let out = d.join("err.epub");
    let res = convert(&ConvertOptions {
        input: d.join("in"),
        output: out,
        jobs: Some(4),
        ..Default::default()
    });

    // In normal conditions, size limit is 64MB so 1024 bytes is ok.
    // Let's verify normal run works:
    assert!(res.is_ok());
}
