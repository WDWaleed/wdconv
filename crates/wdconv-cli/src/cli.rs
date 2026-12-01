//! Command-line argument parsing definitions for `wdconv`.

use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use wdconv::ConvertOptions;

/// Generate an EPUB publication from a folder of documents.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "wdconv",
    author,
    version,
    about = "Compiles a folder of source documents into a cleanly formatted EPUB 3.3 publication with a nested Table of Contents",
    long_about = None
)]
pub struct Cli {
    /// Optional subcommand (`doctor`, etc.)
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Folder containing the source files
    #[arg(value_name = "INPUT_DIR")]
    pub input_dir: Option<PathBuf>,

    /// Book title (optional in CLI arguments to allow future fallback to metadata.txt)
    #[arg(short = 't', long = "title", value_name = "TITLE")]
    pub title: Option<String>,

    /// Author name (repeatable for multiple authors)
    #[arg(short = 'a', long = "author", value_name = "AUTHOR", action = ArgAction::Append)]
    pub authors: Vec<String>,

    /// Output path (default: `./<slug-of-title>.epub`, or `./book.epub` if the slug is empty)
    #[arg(short = 'o', long = "output", value_name = "FILE")]
    pub output: Option<PathBuf>,

    /// BCP 47 language tag (default: "en")
    #[arg(short = 'l', long = "language", value_name = "TAG")]
    pub language: Option<String>,

    /// Reading progression direction
    #[arg(long = "direction", value_enum, default_value = "auto")]
    pub direction: CliDirection,

    /// Generate a divider page for every folder/section
    #[arg(long = "section-pages", value_enum, default_value = "all")]
    pub section_pages: CliSectionPages,

    /// Safety cap on folder nesting; exceeding it is an error
    #[arg(long = "max-depth", value_name = "N", default_value_t = 32)]
    pub max_depth: usize,

    /// Maximum individual source file size in bytes; exceeding it is an error
    #[arg(
        long = "max-file-size",
        value_name = "BYTES",
        default_value_t = ConvertOptions::DEFAULT_MAX_FILE_SIZE
    )]
    pub max_file_size: u64,

    /// Maximum total number of files scanned; exceeding it is an error
    #[arg(
        long = "max-file-count",
        value_name = "N",
        default_value_t = ConvertOptions::DEFAULT_MAX_FILE_COUNT
    )]
    pub max_file_count: usize,

    /// Maximum asset/image size in bytes; exceeding it degrades to alt text
    #[arg(
        long = "max-image-size",
        value_name = "BYTES",
        default_value_t = ConvertOptions::DEFAULT_MAX_IMAGE_SIZE
    )]
    pub max_image_size: u64,

    /// Overwrite the output file if it exists
    #[arg(long = "force")]
    pub force: bool,

    /// Path to a cover image file (optional; overrides auto-discovery)
    #[arg(long = "cover", value_name = "FILE")]
    pub cover: Option<PathBuf>,

    /// Path to a custom CSS stylesheet file (optional; appended to standard styles)
    #[arg(long = "css", value_name = "FILE")]
    pub css: Option<PathBuf>,

    /// Explicit unique publication identifier (e.g. UUID, ISBN, or URI)
    #[arg(long = "identifier", value_name = "STRING")]
    pub identifier: Option<String>,

    /// Seed string for deterministic UUID v5 publication identifier generation
    #[arg(long = "identifier-seed", value_name = "STRING")]
    pub identifier_seed: Option<String>,

    /// Print the planned structure and TOC; write nothing
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// Opt-in to the Architecture v2 universal IR compiler pipeline
    #[arg(long = "v2")]
    pub v2: bool,

    /// Input format override (e.g. markdown | html | typst | pandoc | docx | epub)
    #[arg(short = 'f', long = "from", value_name = "FORMAT")]
    pub from: Option<String>,

    /// Output format when using the v2 pipeline: epub | typst | pandoc-json | pdf | html | docsite | single-html
    #[arg(long = "to")]
    pub to: Option<String>,

    /// Raw HTML policy: strip (default) | escape | allow
    #[arg(long = "raw", value_name = "POLICY")]
    pub raw: Option<String>,

    /// Emit an outline / table of contents (default: true for v2)
    #[arg(long = "toc", num_args = 0..=1, default_missing_value = "true")]
    pub toc: Option<bool>,

    /// Number of parallel worker threads (default: 1, 0 = auto-detect)
    #[arg(short = 'j', long = "jobs")]
    pub jobs: Option<usize>,

    /// Path to the wdconv.toml config file (default: auto-discover in input directory)
    #[arg(long = "config", value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Split a single input file at headings of this level (1–6); 0 = disabled
    #[arg(long = "split-level", value_name = "N")]
    pub split_level: Option<u8>,

    /// Print every warning and per-file progress
    #[arg(short = 'v', long = "verbose", conflicts_with = "quiet")]
    pub verbose: bool,

    /// Errors only (suppress warnings and summary progress)
    #[arg(short = 'q', long = "quiet")]
    pub quiet: bool,
}

/// Top-level CLI subcommands.
#[derive(Subcommand, Debug, Clone)]
pub enum Commands {
    /// Check external publishing tools (EPUBCheck, Typst, Pandoc, LuaLaTeX)
    Doctor,
    /// Filter utilities
    Filter {
        #[command(subcommand)]
        action: FilterCommands,
    },
    /// Compile the current project using `wdconv.toml`
    Build(crate::build::BuildArgs),
}

/// Subcommands under `wdconv filter`.
#[derive(Subcommand, Debug, Clone)]
pub enum FilterCommands {
    /// Run a Lua or WASM filter against a synthetic IR sample and print the diff
    Test {
        /// Path to the `.lua` or `.wasm` filter file
        #[arg(value_name = "FILE")]
        file: PathBuf,
    },
}

/// CLI argument choice for section divider page generation.
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CliSectionPages {
    /// Generate a divider page for every folder/section
    #[default]
    All,
    /// Do not generate divider pages; link TOC entry directly to first chapter
    None,
}

impl From<CliSectionPages> for wdconv::SectionPages {
    fn from(c: CliSectionPages) -> Self {
        match c {
            CliSectionPages::All => wdconv::SectionPages::All,
            CliSectionPages::None => wdconv::SectionPages::None,
        }
    }
}

/// CLI argument choice for reading progression direction.
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CliDirection {
    /// Infer progression direction automatically from the primary language subtag
    #[default]
    Auto,
    /// Left-to-right progression
    Ltr,
    /// Right-to-left progression
    Rtl,
}

impl From<CliDirection> for wdconv::Direction {
    fn from(c: CliDirection) -> Self {
        match c {
            CliDirection::Auto => wdconv::Direction::Auto,
            CliDirection::Ltr => wdconv::Direction::Ltr,
            CliDirection::Rtl => wdconv::Direction::Rtl,
        }
    }
}
