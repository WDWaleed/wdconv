//! Memory scaling regression test for Milestone M01.
//!
//! Asserts invariant I-1 and I-2: peak heap memory while converting must not grow linearly
//! with the number of chapters. A book that is 10x larger in chapters must stay within a tight
//! bounded envelope of the smaller book.
//!
//! Includes a negative control asserting that non-streaming eager reads fail this check.

#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};
use wdconv::{ConvertOptions, convert_dir};

struct CountingAlloc {
    live: AtomicIsize,
    peak: AtomicIsize,
}

impl CountingAlloc {
    const fn new() -> Self {
        Self {
            live: AtomicIsize::new(0),
            peak: AtomicIsize::new(0),
        }
    }

    fn live(&self) -> isize {
        self.live.load(Ordering::SeqCst)
    }

    fn peak(&self) -> isize {
        self.peak.load(Ordering::SeqCst)
    }

    fn reset_peak(&self) {
        self.peak.store(self.live(), Ordering::SeqCst);
    }
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = self.live.fetch_add(l.size() as isize, Ordering::SeqCst) + l.size() as isize;
        self.peak.fetch_max(now, Ordering::SeqCst);
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        self.live.fetch_sub(l.size() as isize, Ordering::SeqCst);
        unsafe { System.dealloc(p, l) };
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        let delta = new_size as isize - l.size() as isize;
        let now = self.live.fetch_add(delta, Ordering::SeqCst) + delta;
        self.peak.fetch_max(now, Ordering::SeqCst);
        unsafe { System.realloc(p, l, new_size) }
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc::new();

const CHAPTER_WORDS: usize = 10_000; // ~60 KiB per chapter

fn generate_test_corpus(dir: &Path, chapter_count: usize) -> u64 {
    fs::create_dir_all(dir).unwrap();
    let mut total_bytes = 0u64;
    let sample_para = "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.</p>\n";

    for i in 1..=chapter_count {
        let mut html = String::from(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Chapter</title></head><body>\n",
        );
        html.push_str(&format!("<h1>Chapter {i}</h1>\n"));
        while html.len() < CHAPTER_WORDS * 6 {
            html.push_str(sample_para);
        }
        html.push_str("</body></html>");
        total_bytes += html.len() as u64;

        let ch_path = dir.join(format!("chapter_{i:04}.html"));
        fs::write(ch_path, html).unwrap();
    }
    total_bytes
}

fn measure_peak_conversion(input_dir: &Path, out_epub: &Path) -> isize {
    let base = ALLOC.live();
    ALLOC.reset_peak();

    let opts = ConvertOptions::builder()
        .title("Memory Test")
        .author("Tester")
        .overwrite(true)
        .build()
        .unwrap();

    let report = convert_dir(input_dir, out_epub, &opts).unwrap();
    assert!(report.chapters > 0);

    let peak = ALLOC.peak() - base;
    let _ = fs::remove_file(out_epub);
    peak
}

#[test]
fn test_peak_memory_streaming_bounded_scaling() {
    let temp = tempfile::tempdir().unwrap();
    let small_dir = temp.path().join("small_20");
    let large_dir = temp.path().join("large_200");

    let small_total = generate_test_corpus(&small_dir, 20);
    let large_total = generate_test_corpus(&large_dir, 200);

    let small_out = temp.path().join("small.epub");
    let large_out = temp.path().join("large.epub");

    // Warm-up to initialize lazy statics / allocator pools
    let _ = measure_peak_conversion(&small_dir, &small_out);

    let peak_small = measure_peak_conversion(&small_dir, &small_out);
    let peak_large = measure_peak_conversion(&large_dir, &large_out);

    println!(
        "Small corpus ({small_total} bytes, 20 ch): peak heap = {} KiB",
        peak_small / 1024
    );
    println!(
        "Large corpus ({large_total} bytes, 200 ch): peak heap = {} KiB",
        peak_large / 1024
    );

    // Negative control (asserting that eager reading of all chapters fails the streaming test)
    let naive_peak = {
        let base = ALLOC.live();
        ALLOC.reset_peak();
        let mut all = Vec::new();
        for entry in fs::read_dir(&large_dir).unwrap().flatten() {
            if entry.path().extension().is_some_and(|e| e == "html") {
                if let Ok(content) = fs::read_to_string(entry.path()) {
                    all.push(content);
                }
            }
        }
        let peak = ALLOC.peak() - base;
        drop(all);
        peak
    };

    assert!(
        naive_peak as u64 >= large_total * 8 / 10,
        "Negative control failed: naive read should have consumed >= 80% of corpus ({naive_peak} vs {large_total})"
    );

    // Assert that the 10x larger book uses at most ~2.0x of the small peak heap
    assert!(
        (peak_large as f64) < (peak_small as f64) * 2.0 + 1024.0 * 1024.0,
        "Streaming memory regression: 10x chapter count caused peak heap to explode ({peak_small} -> {peak_large})"
    );

    // Assert absolute peak is far below total corpus size
    assert!(
        (peak_large as u64) < large_total / 3,
        "Peak heap ({peak_large}) is not far below corpus size ({large_total})"
    );
}
