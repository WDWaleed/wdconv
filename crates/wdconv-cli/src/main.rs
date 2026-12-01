use clap::Parser;
use std::env;
use std::path::PathBuf;
use std::process;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::Level;

mod build;
mod cli;
mod doctor;
mod filter_test;
mod output;

use cli::{Cli, Commands, FilterCommands};
use output::ConsoleReporter;
use wdconv::ConvertOptions;

fn main() {
    let args = Cli::parse();

    // Initialise structured logging. Level follows --verbose / --quiet flags.
    let log_level = if args.verbose {
        Level::DEBUG
    } else if args.quiet {
        Level::ERROR
    } else {
        Level::INFO
    };
    tracing_subscriber::fmt()
        .with_max_level(log_level)
        .with_writer(std::io::stderr)
        .init();

    let reporter = ConsoleReporter::new(args.verbose, args.quiet);

    if let Err(err) = run(args, &reporter) {
        reporter.error(&err);
        process::exit(1);
    }
}

fn run(args: Cli, reporter: &ConsoleReporter) -> Result<(), String> {
    let quiet = args.quiet;
    if let Some(cmd) = args.command {
        return match cmd {
            Commands::Doctor => doctor::run_doctor(),
            Commands::Filter { action } => match action {
                FilterCommands::Test { file } => filter_test::run_filter_test(&file),
            },
            Commands::Build(build_args) => build::run_build(build_args, quiet),
        };
    }

    let input_dir = args.input_dir.clone().ok_or_else(|| {
        "input path missing: pass INPUT_DIR or a subcommand (e.g. `doctor`)".to_string()
    })?;

    let output_ext_v2 = args
        .output
        .as_ref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "typ"
                    | "typst"
                    | "json"
                    | "pandoc"
                    | "docx"
                    | "tex"
                    | "latex"
                    | "html"
                    | "htm"
                    | "md"
                    | "markdown"
            )
        })
        .unwrap_or(false);

    // .docx, .epub, .typ/.typst, and .adoc/.asciidoc/.asc inputs route to v2.
    let input_is_v2_ext = input_dir
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            e.eq_ignore_ascii_case("docx")
                || e.eq_ignore_ascii_case("epub")
                || e.eq_ignore_ascii_case("typ")
                || e.eq_ignore_ascii_case("typst")
                || e.eq_ignore_ascii_case("adoc")
                || e.eq_ignore_ascii_case("asciidoc")
                || e.eq_ignore_ascii_case("asc")
                || e.eq_ignore_ascii_case("ipynb")
        });

    if args.v2 || args.from.is_some() || args.to.is_some() || output_ext_v2 || input_is_v2_ext {
        return run_v2(args, input_dir, reporter);
    }

    // Validate title presence (declared optional in clap to allow future metadata.txt fallback)
    let title = match args.title {
        Some(ref t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => return Err("title missing: pass --title".to_string()),
    };

    // Validate author presence (repeatable in CLI, but at least one required)
    if args.authors.is_empty() || args.authors.iter().all(|a| a.trim().is_empty()) {
        return Err("author missing: pass --author".to_string());
    }

    // Verify input directory exists
    if !input_dir.exists() {
        return Err(format!(
            "input path does not exist: {}",
            input_dir.display()
        ));
    }
    if !input_dir.is_dir() {
        return Err(format!(
            "input path is not a directory: {}",
            input_dir.display()
        ));
    }

    // Determine output file path
    let output_path = match args.output {
        Some(p) => p,
        None => default_output_path(&title),
    };

    // Check if output already exists and --force was not specified
    if output_path.exists() && !args.force {
        return Err(format!(
            "output file already exists: {} (pass --force to overwrite)",
            output_path.display()
        ));
    }

    // Parse SOURCE_DATE_EPOCH if present for reproducible builds
    let modified = parse_source_date_epoch()?;

    // Build library ConvertOptions
    let mut builder = ConvertOptions::builder();
    builder = builder
        .title(&title)
        .authors(args.authors)
        .language(args.language.unwrap_or_else(|| "en".to_string()))
        .direction(args.direction.into())
        .section_pages(args.section_pages.into())
        .max_depth(args.max_depth)
        .max_file_size(args.max_file_size)
        .max_file_count(args.max_file_count)
        .max_image_size(args.max_image_size)
        .overwrite(args.force);

    if let Some(cover) = args.cover {
        builder = builder.cover(cover);
    }

    if let Some(ref css_path) = args.css {
        let css_content = std::fs::read_to_string(css_path)
            .map_err(|e| format!("failed to read custom CSS at '{}': {e}", css_path.display()))?;
        builder = builder.custom_css(css_content);
    }

    if let Some(id) = args.identifier {
        builder = builder.identifier(id);
    }

    if let Some(seed) = args.identifier_seed {
        builder = builder.identifier_seed(seed);
    }

    if let Some(m) = modified {
        builder = builder.modified(m);
    }

    let options = builder.build().map_err(|e| e.to_string())?;

    if args.dry_run {
        reporter.progress(&format!("Scanning {} ...", input_dir.display()));
        let (plan, report) =
            wdconv::plan_dir_with_report(&input_dir, &options).map_err(|e| e.to_string())?;

        reporter
            .print_tree(&plan.to_string())
            .map_err(|e| e.to_string())?;

        if !args.quiet {
            if args.verbose {
                for w in &report.warnings {
                    reporter.warn(&w.to_string());
                }
            }
            let warn_text = if report.warnings.len() == 1 {
                "1 warning".to_string()
            } else {
                format!("{} warnings", report.warnings.len())
            };
            reporter.progress(&format!(
                "Planned {} chapters, {} sections ({warn_text})",
                report.chapters, report.sections
            ));
        }
        return Ok(());
    }

    reporter.progress(&format!("Scanning {} ...", input_dir.display()));
    reporter.progress("Converting files ...");

    let report =
        wdconv::convert_dir(&input_dir, &output_path, &options).map_err(|e| e.to_string())?;

    reporter.finish(&output_path.display().to_string(), &report);
    Ok(())
}

/// Generates the default output filename from the title and optional target format.
pub(crate) fn default_output_path_with_format(title: &str, format: Option<&str>) -> PathBuf {
    let slug = wdconv::generate_slug(title, 40);
    let stem = if slug.is_empty() {
        "book".to_string()
    } else {
        slug
    };
    let ext = match format.map(|f| f.to_ascii_lowercase()).as_deref() {
        Some("typst") | Some("typ") => "typ",
        Some("pandoc-json") | Some("json") => "json",
        Some("pdf") => "pdf",
        Some("docx") => "docx",
        Some("latex") | Some("tex") => "tex",
        Some("markdown") | Some("md") => "md",
        Some("single-html") | Some("html") => "html",
        Some("docsite") => "site",
        _ => "epub",
    };

    PathBuf::from(format!("{stem}.{ext}"))
}

/// Generates the default output filename from the title: `./<slug>.epub`, or `./book.epub`.
fn default_output_path(title: &str) -> PathBuf {
    default_output_path_with_format(title, None)
}

/// Parses the standard `SOURCE_DATE_EPOCH` environment variable into a `SystemTime`.
fn parse_source_date_epoch() -> Result<Option<SystemTime>, String> {
    match env::var("SOURCE_DATE_EPOCH") {
        Ok(val) => {
            let secs: u64 = val
                .trim()
                .parse()
                .map_err(|_| format!("invalid SOURCE_DATE_EPOCH value: '{val}'"))?;
            Ok(Some(UNIX_EPOCH + Duration::from_secs(secs)))
        }
        Err(env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(format!("failed to read SOURCE_DATE_EPOCH: {e}")),
    }
}

fn run_v2(args: Cli, input_dir: PathBuf, reporter: &ConsoleReporter) -> Result<(), String> {
    if args.dry_run {
        reporter.progress(&format!("Scanning {} ...", input_dir.display()));
        let limits = wdconv_core::Limits::default();
        let report = wdconv_core::Report::new();
        let chapters =
            wdconv::v2::plan_chapters(&input_dir, &limits, &report).map_err(|e| e.to_string())?;
        let mut tree = String::new();
        for ch in &chapters {
            let path = if ch.dirs.is_empty() {
                ch.stem.clone()
            } else {
                format!("{}/{}", ch.dirs.join("/"), ch.stem)
            };
            tree.push_str(&format!("  [{}] {}\n", ch.index + 1, path));
        }
        reporter.print_tree(&tree).map_err(|e| e.to_string())?;
        if !args.quiet {
            reporter.progress(&format!("Planned {} chapters (dry-run)", chapters.len()));
        }
        return Ok(());
    }

    let output_path = match args.output {
        Some(p) => p,
        None => {
            let title = args.title.as_deref().unwrap_or("book");
            default_output_path_with_format(title, args.to.as_deref())
        }
    };
    if output_path.exists() && !args.force {
        return Err(format!(
            "output file already exists: {} (pass --force to overwrite)",
            output_path.display()
        ));
    }
    let opts = wdconv::v2::ConvertOptions {
        input: input_dir,
        output: output_path.clone(),
        format: args.to,
        input_format: args.from,
        config: args.config,
        title: args.title,
        authors: args.authors,
        language: args.language,
        identifier: args.identifier,
        rtl: matches!(args.direction, cli::CliDirection::Rtl),
        raw: args.raw,
        css: args.css,
        cover: args.cover,
        toc: args.toc.unwrap_or(true),
        jobs: args.jobs,
        split_level: args.split_level,
    };
    let summary = wdconv::v2::convert(&opts).map_err(|e| e.to_string())?;
    for d in &summary.diagnostics {
        if d.severity == wdconv_core::Severity::Warning {
            eprintln!("warning[{}]: {}", d.code, d.message);
        }
    }
    if !args.quiet {
        eprintln!(
            "Compiled {} chapters, {} assets into {}",
            summary.chapters,
            summary.assets,
            output_path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_output_path() {
        assert_eq!(
            default_output_path("My Book"),
            PathBuf::from("my-book.epub")
        );
        assert_eq!(
            default_output_path("Éléphant & Co"),
            PathBuf::from("elephant-co.epub")
        );
        assert_eq!(default_output_path(""), PathBuf::from("book.epub"));
        assert_eq!(default_output_path("!@#$%^"), PathBuf::from("book.epub"));
        assert_eq!(
            default_output_path("日本語"),
            PathBuf::from("ri-ben-yu.epub")
        );
    }

    #[test]
    fn test_default_output_path_with_format() {
        assert_eq!(
            default_output_path_with_format("My Book", Some("docx")),
            PathBuf::from("my-book.docx")
        );
        assert_eq!(
            default_output_path_with_format("My Book", Some("pdf")),
            PathBuf::from("my-book.pdf")
        );
        assert_eq!(
            default_output_path_with_format("My Book", Some("typst")),
            PathBuf::from("my-book.typ")
        );
        assert_eq!(
            default_output_path_with_format("My Book", None),
            PathBuf::from("my-book.epub")
        );
    }
}
