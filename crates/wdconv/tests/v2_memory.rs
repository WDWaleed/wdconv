//! Gate for invariants I-1/I-3 (audit S-01, S-02): peak heap while converting must not grow with
//! the number of chapters. A book that is ~10x bigger may use at most ~1.5x the peak of a small
//! one, and the absolute peak must stay far below the total input size.
//!
//! This file contains exactly one test so no other thread allocates while we measure.

#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use v2_common::*;
use wdconv::v2::{ConvertOptions, convert};
use wdconv_core::Severity;
use wdconv_testkit::Counting;

#[global_allocator]
static A: Counting = Counting::new();

const CHAPTER_KIB: usize = 150;

fn make_book(tag: &str, chapters: usize) -> (std::path::PathBuf, u64) {
    let d = tmpdir(tag);
    let mut total = 0u64;
    let para = "Lorem *ipsum* dolor **sit** amet, `code` consectetur [link](https://example.com) adipiscing elit sed do eiusmod tempor.\n\n";
    for i in 0..chapters {
        let mut s = format!("# Chapter {i}\n\n![img](img{}.png)\n\n", i % 8);
        while s.len() < CHAPTER_KIB * 1024 {
            s.push_str(para);
            s.push_str("- item one\n- item two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n");
        }
        total += s.len() as u64;
        write(&d, &format!("{:04}_ch/ch.md", i), s);
    }
    for k in 0..8u8 {
        for i in 0..chapters {
            if i % 8 == k as usize {
                write(&d, &format!("{:04}_ch/img{k}.png", i), png(k));
            }
        }
    }
    (d, total)
}

fn peak_for(d: &std::path::Path) -> isize {
    let out = d.join("out.epub");
    let base = A.live();
    A.reset_peak();
    let mut o = ConvertOptions {
        input: d.to_path_buf(),
        output: out.clone(),
        ..Default::default()
    };
    o.raw = Some("strip".into());
    let s = convert(&o).unwrap();
    assert!(
        s.diagnostics
            .iter()
            .all(|x| x.severity != Severity::Warning),
        "{:?}",
        s.diagnostics
    );
    let peak = A.peak() - base;
    let _ = std::fs::remove_file(out);
    peak
}

#[test]
fn peak_memory_does_not_grow_with_book_size() {
    unsafe {
        std::env::set_var("SOURCE_DATE_EPOCH", "1700000000");
    }
    let (small, small_total) = make_book("mem-small", 20);
    let (large, large_total) = make_book("mem-large", 200);
    // warm-up so one-time allocations (thread locals, lazy statics) don't skew the comparison
    let _ = peak_for(&small);
    let p_small = peak_for(&small);
    let p_large = peak_for(&large);
    eprintln!(
        "input {} KiB -> peak {} KiB; input {} KiB -> peak {} KiB",
        small_total / 1024,
        p_small / 1024,
        large_total / 1024,
        p_large / 1024
    );
    assert!(large_total >= 9 * small_total);
    // Negative control (S-24: a gate must be able to fail): reading the whole book into memory,
    // as the v1 draft did, must be caught by this harness.
    let naive = {
        let base = A.live();
        A.reset_peak();
        let mut all: Vec<String> = Vec::new();
        for e in std::fs::read_dir(&large).unwrap().flatten() {
            if e.path().is_dir() {
                if let Ok(t) = std::fs::read_to_string(e.path().join("ch.md")) {
                    all.push(t);
                }
            }
        }
        let peak = A.peak() - base;
        drop(all);
        peak
    };
    assert!(
        naive as u64 >= large_total * 9 / 10,
        "harness failed to see a non-streaming read: {naive}"
    );
    assert!(
        (p_large as f64) < (p_small as f64) * 1.5 + 512.0 * 1024.0,
        "peak grew with book size: {p_small} -> {p_large}"
    );
    assert!(
        (p_large as u64) < large_total / 4,
        "peak {p_large} is not far below total input {large_total}"
    );
    assert!(
        p_large < 24 * 1024 * 1024,
        "absolute peak {p_large} too high for {CHAPTER_KIB} KiB chapters"
    );
}
