//! Project build mode subcommand (`wdconv build`).
//!
//! Discovers `wdconv.toml` (or uses `--config`) in the project directory and
//! runs the v2 compiler pipeline without requiring positional CLI arguments.

use clap::Args;
use std::path::{Path, PathBuf};

/// Arguments for `wdconv build`.
#[derive(Args, Debug, Clone)]
pub struct BuildArgs {
    /// Project directory containing `wdconv.toml` (default: current directory)
    #[arg(long = "dir", value_name = "DIR")]
    pub dir: Option<PathBuf>,

    /// Explicit path to `wdconv.toml` (overrides `--dir/wdconv.toml`)
    #[arg(long = "config", value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Output format override: epub | typst | pandoc-json | pdf | html | docsite | single-html | docx | latex | markdown
    #[arg(long = "to", value_name = "FORMAT")]
    pub to: Option<String>,

    /// Output file or directory path
    #[arg(short = 'o', long = "output", value_name = "FILE")]
    pub output: Option<PathBuf>,

    /// Overwrite existing output file
    #[arg(long = "force")]
    pub force: bool,

    /// Number of parallel worker threads
    #[arg(short = 'j', long = "jobs")]
    pub jobs: Option<usize>,
}

/// Executes `wdconv build`, compiling the project configured by `wdconv.toml`.
pub fn run_build(args: BuildArgs, quiet: bool) -> Result<(), String> {
    let project_dir = match args.dir {
        Some(ref d) => d.clone(),
        None => std::env::current_dir()
            .map_err(|e| format!("failed to determine current directory: {e}"))?,
    };

    let config_path = match args.config {
        Some(ref c) => c.clone(),
        None => project_dir.join("wdconv.toml"),
    };

    if !config_path.is_file() {
        return Err(format!(
            "project config not found: {} (create `wdconv.toml` or pass --config)",
            config_path.display()
        ));
    }

    let cfg = wdconv::v2::Config::load(&config_path).map_err(|e| e.to_string())?;
    let input_dir = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or(project_dir);

    let output_path = match args.output {
        Some(p) => p,
        None => default_build_output(&input_dir, cfg.book.title.as_deref(), args.to.as_deref()),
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
        config: Some(config_path),
        title: None,
        authors: Vec::new(),
        language: None,
        identifier: None,
        rtl: false,
        raw: None,
        css: None,
        cover: None,
        toc: true,
        jobs: args.jobs,
        split_level: None,
    };

    let summary = wdconv::v2::convert(&opts).map_err(|e| e.to_string())?;
    for d in &summary.diagnostics {
        if d.severity == wdconv_core::Severity::Warning {
            eprintln!("warning[{}]: {}", d.code, d.message);
        }
    }
    if !quiet {
        eprintln!(
            "Compiled {} chapters, {} assets into {}",
            summary.chapters,
            summary.assets,
            output_path.display()
        );
    }
    Ok(())
}

fn default_build_output(base_dir: &Path, title: Option<&str>, format: Option<&str>) -> PathBuf {
    let slug = title
        .map(|t| wdconv::generate_slug(t, 40))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "book".to_string());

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

    base_dir.join(format!("{slug}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_build_output_slug_and_ext() {
        let dir = Path::new("my_proj");
        assert_eq!(
            default_build_output(dir, Some("My Great Book"), None),
            dir.join("my-great-book.epub")
        );
        assert_eq!(
            default_build_output(dir, Some("My Great Book"), Some("docx")),
            dir.join("my-great-book.docx")
        );
        assert_eq!(
            default_build_output(dir, None, Some("pdf")),
            dir.join("book.pdf")
        );
    }
}
