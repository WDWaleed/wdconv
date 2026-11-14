//! Deterministic HTML corpus generator for wdconv benchmarks.
//!
//! Usage:
//!   cargo run --manifest-path bench/gen/Cargo.toml -- \
//!       --chapters 100 --words-per-chapter 1000 \
//!       --images 20 --image-size-kb 50 \
//!       --depth 3 --seed 42 \
//!       --output bench/corpora/medium

use clap::Parser;
use rand::{rngs::SmallRng, Rng, SeedableRng};
use std::{fs, path::PathBuf};

#[derive(Parser)]
#[command(about = "Generates a deterministic HTML corpus for benchmarking")]
struct Args {
    /// Total number of chapter HTML files to generate
    #[arg(long, default_value_t = 10)]
    chapters: usize,

    /// Approximate word count per chapter (each word ~6 chars)
    #[arg(long, default_value_t = 500)]
    words_per_chapter: usize,

    /// Number of PNG image files to generate and reference from HTML
    #[arg(long, default_value_t = 0)]
    images: usize,

    /// Target size in KB for each generated PNG (approximate)
    #[arg(long, default_value_t = 10)]
    image_size_kb: usize,

    /// Number of subdirectory levels (1 = flat, >1 = nested sections)
    #[arg(long, default_value_t = 1)]
    depth: usize,

    /// RNG seed — keep constant for reproducible corpora
    #[arg(long, default_value_t = 42)]
    seed: u64,

    /// Directory to write the corpus into (created fresh each run)
    #[arg(long)]
    output: PathBuf,
}

static LOREM: &[&str] = &[
    "lorem",
    "ipsum",
    "dolor",
    "sit",
    "amet",
    "consectetur",
    "adipiscing",
    "elit",
    "sed",
    "do",
    "eiusmod",
    "tempor",
    "incididunt",
    "ut",
    "labore",
    "et",
    "dolore",
    "magna",
    "aliqua",
    "enim",
    "ad",
    "minim",
    "veniam",
    "quis",
    "nostrud",
    "exercitation",
    "ullamco",
    "laboris",
    "nisi",
    "aliquip",
    "commodo",
    "consequat",
    "duis",
    "aute",
    "irure",
];

fn main() {
    let args = Args::parse();
    let mut rng = SmallRng::seed_from_u64(args.seed);

    // Always start clean
    if args.output.exists() {
        fs::remove_dir_all(&args.output).expect("failed to remove existing output dir");
    }
    fs::create_dir_all(&args.output).expect("failed to create output dir");

    // Write PNG images to the output root so HTML can reference them
    for i in 0..args.images {
        let img_path = args.output.join(format!("img_{:04}.png", i));
        let png = minimal_png(&mut rng, args.image_size_kb);
        fs::write(&img_path, &png).expect("failed to write image");
    }

    // Distribute chapters across subdirectory levels
    let chapters_per_dir = if args.depth > 1 {
        (args.chapters as f64 / args.depth as f64).ceil() as usize
    } else {
        args.chapters
    };

    let mut written = 0usize;
    'outer: for dir_idx in 0..args.depth {
        let dir = if args.depth == 1 {
            args.output.clone()
        } else {
            let d = args
                .output
                .join(format!("{:02}_section_{}", dir_idx + 1, dir_idx + 1));
            fs::create_dir_all(&d).expect("failed to create section dir");
            d
        };

        for _ in 0..chapters_per_dir {
            if written >= args.chapters {
                break 'outer;
            }
            written += 1;

            // Relative path prefix to reach image root from a nested dir
            let img_prefix = if args.depth > 1 { "../" } else { "" };

            let fname = dir.join(format!("{:04}_chapter.html", written));
            let content = generate_chapter(
                &mut rng,
                written,
                args.words_per_chapter,
                args.images,
                img_prefix,
            );
            fs::write(&fname, content.as_bytes()).expect("failed to write chapter");
        }
    }

    println!(
        "Generated {} chapters and {} images into {}",
        written,
        args.images,
        args.output.display()
    );
}

fn generate_chapter(
    rng: &mut SmallRng,
    num: usize,
    words: usize,
    image_count: usize,
    img_prefix: &str,
) -> String {
    let mut body = String::new();
    body.push_str(&format!("<h1>Chapter {num}</h1>\n"));

    let para_count = (words / 80).max(1);
    for _ in 0..para_count {
        body.push_str("<p>");
        for w in 0..80 {
            body.push_str(LOREM[rng.gen_range(0..LOREM.len())]);
            if w < 79 {
                body.push(' ');
            }
        }
        body.push_str("</p>\n");
    }

    if image_count > 0 {
        let img = rng.gen_range(0..image_count);
        body.push_str(&format!(
            r#"<p><img src="{img_prefix}img_{img:04}.png" alt="Figure {num}" /></p>"#
        ));
        body.push('\n');
    }

    format!(
        r#"<!DOCTYPE html>
<html>
<head><meta charset="utf-8" /><title>Chapter {num}</title></head>
<body>
{body}</body>
</html>
"#
    )
}

/// Returns a minimal valid PNG. The first 89 bytes are a 1×1 white PNG; padding
/// bytes are appended so EPUBCheck sees a non-trivial file size for the asset.
fn minimal_png(rng: &mut SmallRng, target_kb: usize) -> Vec<u8> {
    let mut png: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG signature
        0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1×1
        0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
        0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, // IDAT
        0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
        0x00, 0x00, 0x02, 0x00, 0x01, 0xE2, 0x21, 0xBC,
        0x33, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, // IEND
        0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    // Append noise to reach target_kb (EPUBCheck validates PNG structure
    // only up to the IEND marker; trailing bytes are tolerated by most tools)
    let padding = (target_kb * 1024).saturating_sub(png.len());
    for _ in 0..padding {
        png.push(rng.r#gen());
    }
    png
}
