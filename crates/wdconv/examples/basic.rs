//! Basic example demonstrating how to compile a directory of HTML documents
//! into an EPUB 3.3 publication using `wdconv`.
//!
//! Run with:
//! ```bash
//! cargo run --example basic -p wdconv
//! ```

use std::fs;
use wdconv::{ConvertOptions, Direction, SectionPages, convert_dir, plan_dir_with_report};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("=== wdconv Basic Example ===\n");

    // 1. Create a temporary folder structure to serve as input.
    let temp_dir = tempfile::tempdir()?;
    let input_dir = temp_dir.path().join("book_source");
    fs::create_dir_all(&input_dir)?;

    // Create a top-level chapter
    fs::write(
        input_dir.join("01_preface.html"),
        r#"<!DOCTYPE html>
<html>
<head><title>Preface</title></head>
<body>
  <h1>Preface</h1>
  <p>Welcome to this example publication created with <code>wdconv</code>.</p>
</body>
</html>"#,
    )?;

    // Create a nested section folder with sub-chapters
    let section_dir = input_dir.join("02_getting_started");
    fs::create_dir_all(&section_dir)?;

    fs::write(
        section_dir.join("01_installation.html"),
        r#"<!DOCTYPE html>
<html>
<head><title>Installation</title></head>
<body>
  <h1>Installation</h1>
  <p>Add <code>wdconv</code> to your <code>Cargo.toml</code> dependencies.</p>
</body>
</html>"#,
    )?;

    fs::write(
        section_dir.join("02_quickstart.html"),
        r#"<!DOCTYPE html>
<html>
<head><title>Quick Start</title></head>
<body>
  <h1>Quick Start</h1>
  <p>Call <code>wdconv::convert_dir</code> to compile your structured book folder.</p>
</body>
</html>"#,
    )?;

    // 2. Configure conversion options using the builder pattern.
    let options = ConvertOptions::builder()
        .title("Getting Started with wdconv")
        .author("Rust Developer")
        .language("en")
        .direction(Direction::Ltr)
        .section_pages(SectionPages::All)
        .max_depth(10)
        .overwrite(true)
        .build()?;

    // 3. Optional: Inspect the planned structure before compiling.
    let (plan, _report) = plan_dir_with_report(&input_dir, &options)?;
    println!("Planned EPUB structure ({} entries):", plan.entries.len());
    for entry in &plan.entries {
        println!("  - [{:?}] {}", entry.kind, entry.title);
    }
    println!();

    // 4. Convert the directory into a valid EPUB 3.3 archive.
    let output_epub = temp_dir.path().join("output.epub");
    println!(
        "Compiling {} to {}...",
        input_dir.display(),
        output_epub.display()
    );

    let report = convert_dir(&input_dir, &output_epub, &options)?;

    // 5. Display compilation statistics and any warnings.
    println!("\nCompilation completed successfully!");
    println!("  Chapters compiled: {}", report.chapters);
    println!("  Sections created:  {}", report.sections);
    println!("  Assets processed:  {}", report.assets);
    println!("  Warnings reported: {}", report.warnings.len());

    for warning in &report.warnings {
        println!("    [Warning] {:?}: {}", warning.kind, warning.message);
    }

    let file_size = fs::metadata(&output_epub)?.len();
    println!("\nGenerated EPUB size: {} bytes", file_size);

    println!("\n=== Done ===");
    Ok(())
}
