//! Criterion microbenchmarks for the wdconv epub pipeline.
//!
//! Run with:
//!   cargo bench --manifest-path bench/criterion/Cargo.toml
//!
//! HTML reports appear at:
//!   target/criterion/report/index.html

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;
use std::path::PathBuf;
use tempfile::tempdir;
use wdconv::{ConvertOptions, Report};

/// Resolve a corpus by name relative to this crate's manifest directory.
fn corpus(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent() // bench/criterion -> bench/
        .unwrap()
        .join("corpora")
        .join(name)
}

fn default_options() -> ConvertOptions {
    ConvertOptions::builder()
        .title("Benchmark Book")
        .author("Bench Author")
        .language("en")
        .build()
        .expect("valid options")
}

// ---------------------------------------------------------------------------
// Individual pipeline stage benchmarks (small corpus only)
// ---------------------------------------------------------------------------

fn bench_scan_dir(c: &mut Criterion) {
    let input = corpus("small");
    assert!(input.exists(), "small corpus missing — run M3.1 first");
    let options = default_options();

    c.bench_function("scan_dir/small", |b| {
        b.iter(|| {
            let mut report = Report::new();
            wdconv::scan_dir(black_box(&input), black_box(&options), &mut report).unwrap()
        });
    });
}

fn bench_build_book(c: &mut Criterion) {
    let input = corpus("small");
    assert!(input.exists(), "small corpus missing — run M3.1 first");
    let options = default_options();

    c.bench_function("build_book/small", |b| {
        b.iter(|| wdconv::build_book(black_box(&input), black_box(&options)).unwrap());
    });
}

fn bench_write_epub(c: &mut Criterion) {
    let input = corpus("small");
    assert!(input.exists(), "small corpus missing — run M3.1 first");
    let options = default_options();
    let (book, _) = wdconv::build_book(&input, &options).unwrap();

    c.bench_function("write_epub/small", |b| {
        b.iter(|| {
            let mut buf = Vec::with_capacity(512 * 1024);
            wdconv::write_epub(black_box(&book), black_box(std::io::Cursor::new(&mut buf)))
                .unwrap();
        });
    });
}

// ---------------------------------------------------------------------------
// Full pipeline across all three corpora
// ---------------------------------------------------------------------------

fn bench_convert_dir(c: &mut Criterion) {
    let corpora = [("small", 10u64), ("medium", 100), ("large", 500)];

    let mut group = c.benchmark_group("convert_dir");
    for (name, file_count) in corpora {
        let input = corpus(name);
        if !input.exists() {
            eprintln!("corpus '{name}' not found — skipping (run M3 first)");
            continue;
        }
        let options = default_options();

        group.throughput(Throughput::Elements(file_count));
        group.sample_size(if name == "large" { 10 } else { 20 });

        group.bench_with_input(BenchmarkId::from_parameter(name), name, |b, _| {
            b.iter(|| {
                let dir = tempdir().unwrap();
                let out = dir.path().join("out.epub");
                wdconv::convert_dir(
                    black_box(&input),
                    black_box(&out),
                    black_box(&options),
                )
                .expect("conversion failed");
            });
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    bench_scan_dir,
    bench_build_book,
    bench_write_epub,
    bench_convert_dir,
);
criterion_main!(benches);
