//! Deterministic multi-format corpus generator for wdconv benchmarks.
//!
//! Usage:
//!   cargo run --manifest-path bench/gen/Cargo.toml -- \
//!       --chapters 100 --words-per-chapter 1000 \
//!       --images 20 --image-size-kb 50 \
//!       --depth 3 --seed 42 --format html \
//!       --output bench/corpora/medium

use clap::{Parser, ValueEnum};
use rand::{rngs::SmallRng, Rng, SeedableRng};
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Format {
    Html,
    Markdown,
    Typst,
    Asciidoc,
    Ipynb,
}

#[derive(Parser)]
#[command(about = "Generates a deterministic multi-format corpus for benchmarking")]
struct Args {
    /// Total number of chapter files to generate
    #[arg(long, default_value_t = 10)]
    chapters: usize,

    /// Approximate word count per chapter (each word ~6 chars)
    #[arg(long, default_value_t = 500)]
    words_per_chapter: usize,

    /// Number of PNG image files to generate and reference from chapters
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

    /// Output format of generated chapter files
    #[arg(long, value_enum, default_value_t = Format::Html)]
    format: Format,

    /// Include base64 PNG plot outputs in generated ipynb notebooks
    #[arg(long, default_value_t = false)]
    ipynb_plots: bool,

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

            let ext = match args.format {
                Format::Html => "html",
                Format::Markdown => "md",
                Format::Typst => "typ",
                Format::Asciidoc => "adoc",
                Format::Ipynb => "ipynb",
            };
            let fname = dir.join(format!("{:04}_chapter.{ext}", written));
            let content = generate_chapter(
                &mut rng,
                args.format,
                written,
                args.words_per_chapter,
                args.images,
                img_prefix,
                args.ipynb_plots,
                args.image_size_kb,
            );
            fs::write(&fname, content.as_bytes()).expect("failed to write chapter");
        }
    }

    println!(
        "Generated {} {:?} chapters and {} images into {}",
        written,
        args.format,
        args.images,
        args.output.display()
    );
}

fn random_paragraphs(rng: &mut SmallRng, words: usize) -> Vec<String> {
    let para_count = (words / 80).max(1);
    let mut paras = Vec::with_capacity(para_count);
    for _ in 0..para_count {
        let mut p = String::with_capacity(80 * 7);
        for w in 0..80 {
            p.push_str(LOREM[rng.gen_range(0..LOREM.len())]);
            if w < 79 {
                p.push(' ');
            }
        }
        paras.push(p);
    }
    paras
}

#[allow(clippy::too_many_arguments)]
fn generate_chapter(
    rng: &mut SmallRng,
    format: Format,
    num: usize,
    words: usize,
    image_count: usize,
    img_prefix: &str,
    ipynb_plots: bool,
    image_size_kb: usize,
) -> String {
    let paras = random_paragraphs(rng, words);
    let img_ref = if image_count > 0 {
        let img = rng.gen_range(0..image_count);
        Some(format!("{img_prefix}img_{img:04}.png"))
    } else {
        None
    };

    match format {
        Format::Html => {
            let mut body = format!("<h1>Chapter {num}</h1>\n");
            for p in &paras {
                body.push_str("<p>");
                body.push_str(p);
                body.push_str("</p>\n");
            }
            if let Some(ref img) = img_ref {
                body.push_str(&format!(r#"<p><img src="{img}" alt="Figure {num}" /></p>"#));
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
        Format::Markdown => {
            let mut out = format!("# Chapter {num}\n\n");
            for p in &paras {
                out.push_str(p);
                out.push_str("\n\n");
            }
            if let Some(ref img) = img_ref {
                out.push_str(&format!("![Figure {num}]({img})\n"));
            }
            out
        }
        Format::Typst => {
            let mut out = format!("= Chapter {num}\n\n");
            for p in &paras {
                out.push_str(p);
                out.push_str("\n\n");
            }
            if let Some(ref img) = img_ref {
                out.push_str(&format!("#image(\"{img}\", alt: \"Figure {num}\")\n"));
            }
            out
        }
        Format::Asciidoc => {
            let mut out = format!("= Chapter {num}\n\n");
            for p in &paras {
                out.push_str(p);
                out.push_str("\n\n");
            }
            if let Some(ref img) = img_ref {
                out.push_str(&format!("image::{img}[Figure {num}]\n"));
            }
            out
        }
        Format::Ipynb => {
            let mut md_lines = format!("\"# Chapter {num}\\n\"");
            for p in &paras {
                md_lines.push_str(&format!(",\n        \"\\n{p}\\n\""));
            }
            let plot_output = if ipynb_plots {
                let png = minimal_png(rng, image_size_kb.min(4));
                let b64 = base64_encode(&png);
                format!(
                    ",\n        {{\n          \"output_type\": \"display_data\",\n          \"data\": {{\n            \"image/png\": \"{b64}\",\n            \"text/plain\": [\"<Figure size 640x480>\"]\n          }},\n          \"metadata\": {{}}\n        }}"
                )
            } else {
                String::new()
            };
            format!(
                r#"{{
  "nbformat": 4,
  "nbformat_minor": 5,
  "metadata": {{
    "kernelspec": {{ "display_name": "Python 3", "language": "python", "name": "python3" }},
    "language_info": {{ "name": "python", "version": "3.10.0" }}
  }},
  "cells": [
    {{
      "cell_type": "markdown",
      "metadata": {{}},
      "source": [
        {md_lines}
      ]
    }},
    {{
      "cell_type": "code",
      "execution_count": {num},
      "metadata": {{}},
      "source": [
        "x = {num}\n",
        "print(f\"Chapter {{x}} ready\")\n"
      ],
      "outputs": [
        {{
          "output_type": "stream",
          "name": "stdout",
          "text": ["Chapter {num} ready\n"]
        }}{plot_output}
      ]
    }}
  ]
}}
"#
            )
        }
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
    }
    out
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
