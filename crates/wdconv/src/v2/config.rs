use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use wdconv_core::{Error, Result};

/// Maximum config inheritance depth to prevent infinite loops on non-circular errors.
const MAX_EXTENDS_DEPTH: usize = 16;

// ---------------------------------------------------------------------------
// Config structs (all keys from spec 01 §5)
// ---------------------------------------------------------------------------

/// `wdconv.toml`. Unknown keys are errors, so typos are never silently ignored (S-25).
/// Precedence: CLI flag > `wdconv.toml` > built-in default.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Inherit from another config file; paths relative to the **child** config's directory.
    #[serde(rename = "extends")]
    pub extends: Option<PathBuf>,
    pub book: BookConfig,
    pub build: BuildConfig,
    pub input: InputConfig,
    pub output: OutputConfig,
    pub academic: AcademicConfig,
    pub filters: Vec<FilterConfig>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BookConfig {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub identifier: Option<String>,
    /// `"ltr"` or `"rtl"`.
    pub direction: Option<String>,
    /// Path to cover image file (relative to config file).
    pub cover: Option<PathBuf>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    /// ISO 8601 date string, e.g. `"2024-01-15"`.
    pub publication_date: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BuildConfig {
    /// Number of worker threads for parallel parse.
    pub jobs: Option<usize>,
    /// Generate a divider page for every section folder.
    pub section_pages: Option<bool>,
    /// Use natural-numeric sort for file names.
    pub natural_sort: Option<bool>,
    /// Strip leading numbering from chapter titles (e.g. `"01 Intro"` → `"Intro"`).
    pub strip_numbering_from_titles: Option<bool>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InputConfig {
    /// `"strip"` (default), `"escape"` or `"allow"`.
    pub raw: Option<String>,
    pub max_depth: Option<usize>,
    pub max_files: Option<usize>,
    pub max_file_mib: Option<u64>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    /// Split a single large file at ATX headings of this level (1–6). `0` = disabled.
    pub split_level: Option<u8>,
    /// DOCX tracked changes policy: `"accept"` (default), `"reject"`, or `"ignore"`.
    pub docx_tracked_changes: Option<String>,
    /// Allow AsciiDoc `include::` directives within the input root (default: `true`).
    pub asciidoc_allow_includes: Option<bool>,
    /// Maximum AsciiDoc `include::` nesting depth (default: `16`).
    pub asciidoc_max_include_depth: Option<usize>,
    /// Maximum byte size per Jupyter cell output (default: 4 MiB; 16 MiB aggregate).
    pub ipynb_max_output_bytes: Option<u64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OutputConfig {
    /// Extra stylesheet, relative to the config file.
    pub css: Option<PathBuf>,
    /// Enable syntax highlighting for code blocks (default: true).
    pub highlight: Option<bool>,
    /// `syntect` theme name (default: `"InspiredGitHub"`).
    pub highlight_theme: Option<String>,
    pub epub: EpubConfig,
    pub pdf: PdfConfig,
    pub html: HtmlConfig,
    pub docx: Option<DocxConfig>,
    pub latex: Option<LatexConfig>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LatexConfig {
    pub class: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DocxConfig {
    pub toc: Option<bool>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct EpubConfig {
    pub cover: Option<PathBuf>,
    pub css: Option<PathBuf>,
    pub toc_depth: Option<u8>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PdfConfig {
    pub paper: Option<String>,
    pub margin: Option<String>,
    pub font: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HtmlConfig {
    pub theme: Option<String>,
    pub search: Option<bool>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AcademicConfig {
    pub bibliography: Option<PathBuf>,
    pub csl: Option<PathBuf>,
    pub citation_style: Option<String>,
    pub placement: Option<String>,
}

/// `[[filters]]` table entry.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterConfig {
    #[serde(rename = "type")]
    pub filter_type: String,
    pub path: PathBuf,
}

// ---------------------------------------------------------------------------
// Environment variable expansion
// ---------------------------------------------------------------------------

/// Expand `${VAR}`, `${VAR:-default}`, `${VAR:=default}`, `$VAR`, and `$$` in `text`.
/// Returns an error when a variable is not set and no default is provided.
pub fn expand_env(text: &str) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('$') => {
                // `$$` → literal `$`
                chars.next();
                out.push('$');
            }
            Some('{') => {
                chars.next(); // consume '{'
                // Collect until '}'
                let mut inner = String::new();
                let mut closed = false;
                for ch in chars.by_ref() {
                    if ch == '}' {
                        closed = true;
                        break;
                    }
                    inner.push(ch);
                }
                if !closed {
                    return Err(Error::Config(format!(
                        "unterminated `${{` in config value: `{text}`"
                    )));
                }
                // Check for `:-` or `:=` default separator
                let (var_name, default_val) = if let Some(pos) = inner.find(":-") {
                    (&inner[..pos], Some(&inner[pos + 2..]))
                } else if let Some(pos) = inner.find(":=") {
                    (&inner[..pos], Some(&inner[pos + 2..]))
                } else {
                    (inner.as_str(), None)
                };
                if var_name.is_empty() {
                    return Err(Error::Config(format!(
                        "empty variable name in `${{...}}` in config value: `{text}`"
                    )));
                }
                match std::env::var(var_name) {
                    Ok(val) => out.push_str(&val),
                    Err(_) => match default_val {
                        Some(d) => out.push_str(d),
                        None => {
                            return Err(Error::Config(format!(
                                "environment variable `{var_name}` is not set (no default provided)"
                            )));
                        }
                    },
                }
            }
            Some(c2) if c2.is_ascii_alphabetic() || c2 == '_' => {
                // Bare `$VAR` — collect identifier chars
                let mut var_name = String::new();
                while let Some(&ch) = chars.peek() {
                    if ch.is_ascii_alphanumeric() || ch == '_' {
                        var_name.push(ch);
                        chars.next();
                    } else {
                        break;
                    }
                }
                match std::env::var(&var_name) {
                    Ok(val) => out.push_str(&val),
                    Err(_) => {
                        return Err(Error::Config(format!(
                            "environment variable `{var_name}` is not set"
                        )));
                    }
                }
            }
            _ => {
                // Lone `$` — pass through literally
                out.push('$');
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Config loading with `extends` inheritance
// ---------------------------------------------------------------------------

impl Config {
    /// Load a config from `path`, perform environment variable expansion on the raw TOML
    /// text, and recursively resolve any `extends` chain (cycle-safe, depth-limited).
    pub fn load(path: &Path) -> Result<Config> {
        let canonical = path.canonicalize().map_err(|e| Error::io(path, e))?;
        let mut visited = HashSet::new();
        load_recursive(&canonical, &mut visited, 0)
    }
}

fn load_recursive(path: &Path, visited: &mut HashSet<PathBuf>, depth: usize) -> Result<Config> {
    if depth > MAX_EXTENDS_DEPTH {
        return Err(Error::Config(format!(
            "config `extends` chain exceeds the maximum depth of {MAX_EXTENDS_DEPTH} at `{}`",
            path.display()
        )));
    }
    if !visited.insert(path.to_path_buf()) {
        return Err(Error::Config(format!(
            "config `extends` cycle detected at `{}`",
            path.display()
        )));
    }

    let raw = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let expanded =
        expand_env(&raw).map_err(|e| Error::Config(format!("{}: {e}", path.display())))?;
    let mut child: Config =
        toml::from_str(&expanded).map_err(|e| Error::Config(format!("{}: {e}", path.display())))?;

    let cfg_dir = path.parent().unwrap_or(Path::new("."));

    // Resolve `extends`
    if let Some(ref extends_rel) = child.extends.clone() {
        let base_path = cfg_dir.join(extends_rel);
        let base_canonical = base_path
            .canonicalize()
            .map_err(|e| Error::io(&base_path, e))?;
        let base = load_recursive(&base_canonical, visited, depth + 1)?;
        let base_dir = base_canonical.parent().unwrap_or(Path::new("."));
        child = merge_with_base(child, base, cfg_dir, base_dir);
    }

    Ok(child)
}

/// Merge `child` on top of `base`. Child non-`None` scalar values win; child non-empty
/// vectors replace base vectors; `[output]`, `[academic]` sub-tables are merged field-by-field.
/// Relative paths in the **base** config (`cover`, `css`, `bibliography`, `csl`, filter `path`,
/// `extends`) are re-based relative to `cfg_dir` (the child config's directory).
fn merge_with_base(child: Config, base: Config, cfg_dir: &Path, base_dir: &Path) -> Config {
    Config {
        extends: child.extends,
        book: merge_book(child.book, base.book, cfg_dir, base_dir),
        build: merge_build(child.build, base.build),
        input: merge_input(child.input, base.input),
        output: merge_output(child.output, base.output, cfg_dir, base_dir),
        academic: merge_academic(child.academic, base.academic, cfg_dir, base_dir),
        filters: if child.filters.is_empty() {
            rebase_filters(base.filters, cfg_dir, base_dir)
        } else {
            child.filters
        },
    }
}

/// Re-base a relative `PathBuf` from `base_dir` to `cfg_dir`.
/// We resolve to an absolute path (joining with `base_dir`). This is safe because
/// `cfg_dir` is the child config's directory and the child knows how to find the absolute path.
fn rebase_path(p: PathBuf, _cfg_dir: &Path, base_dir: &Path) -> PathBuf {
    if p.is_absolute() { p } else { base_dir.join(p) }
}

fn rebase_opt_path(opt: Option<PathBuf>, cfg_dir: &Path, base_dir: &Path) -> Option<PathBuf> {
    opt.map(|p| rebase_path(p, cfg_dir, base_dir))
}

fn rebase_filters(
    filters: Vec<FilterConfig>,
    cfg_dir: &Path,
    base_dir: &Path,
) -> Vec<FilterConfig> {
    filters
        .into_iter()
        .map(|f| FilterConfig {
            filter_type: f.filter_type,
            path: rebase_path(f.path, cfg_dir, base_dir),
        })
        .collect()
}

fn merge_book(child: BookConfig, base: BookConfig, cfg_dir: &Path, base_dir: &Path) -> BookConfig {
    BookConfig {
        title: child.title.or(base.title),
        subtitle: child.subtitle.or(base.subtitle),
        authors: if child.authors.is_empty() {
            base.authors
        } else {
            child.authors
        },
        language: child.language.or(base.language),
        identifier: child.identifier.or(base.identifier),
        direction: child.direction.or(base.direction),
        cover: child
            .cover
            .or_else(|| rebase_opt_path(base.cover, cfg_dir, base_dir)),
        publisher: child.publisher.or(base.publisher),
        description: child.description.or(base.description),
        publication_date: child.publication_date.or(base.publication_date),
    }
}

fn merge_build(child: BuildConfig, base: BuildConfig) -> BuildConfig {
    BuildConfig {
        jobs: child.jobs.or(base.jobs),
        section_pages: child.section_pages.or(base.section_pages),
        natural_sort: child.natural_sort.or(base.natural_sort),
        strip_numbering_from_titles: child
            .strip_numbering_from_titles
            .or(base.strip_numbering_from_titles),
    }
}

fn merge_input(child: InputConfig, base: InputConfig) -> InputConfig {
    InputConfig {
        raw: child.raw.or(base.raw),
        max_depth: child.max_depth.or(base.max_depth),
        max_files: child.max_files.or(base.max_files),
        max_file_mib: child.max_file_mib.or(base.max_file_mib),
        include: if child.include.is_empty() {
            base.include
        } else {
            child.include
        },
        exclude: if child.exclude.is_empty() {
            base.exclude
        } else {
            child.exclude
        },
        split_level: child.split_level.or(base.split_level),
        docx_tracked_changes: child.docx_tracked_changes.or(base.docx_tracked_changes),
        asciidoc_allow_includes: child
            .asciidoc_allow_includes
            .or(base.asciidoc_allow_includes),
        asciidoc_max_include_depth: child
            .asciidoc_max_include_depth
            .or(base.asciidoc_max_include_depth),
        ipynb_max_output_bytes: child.ipynb_max_output_bytes.or(base.ipynb_max_output_bytes),
    }
}

fn merge_output(
    child: OutputConfig,
    base: OutputConfig,
    cfg_dir: &Path,
    base_dir: &Path,
) -> OutputConfig {
    OutputConfig {
        css: child
            .css
            .or_else(|| rebase_opt_path(base.css, cfg_dir, base_dir)),
        highlight: child.highlight.or(base.highlight),
        highlight_theme: child.highlight_theme.or(base.highlight_theme),
        epub: merge_epub(child.epub, base.epub, cfg_dir, base_dir),
        pdf: merge_pdf(child.pdf, base.pdf),
        html: merge_html(child.html, base.html),
        docx: match (child.docx, base.docx) {
            (Some(c), Some(b)) => Some(DocxConfig {
                toc: c.toc.or(b.toc),
            }),
            (Some(c), None) => Some(c),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        },
        latex: match (child.latex, base.latex) {
            (Some(c), Some(b)) => Some(LatexConfig {
                class: c.class.or(b.class),
            }),
            (Some(c), None) => Some(c),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        },
    }
}

fn merge_epub(child: EpubConfig, base: EpubConfig, cfg_dir: &Path, base_dir: &Path) -> EpubConfig {
    EpubConfig {
        cover: child
            .cover
            .or_else(|| rebase_opt_path(base.cover, cfg_dir, base_dir)),
        css: child
            .css
            .or_else(|| rebase_opt_path(base.css, cfg_dir, base_dir)),
        toc_depth: child.toc_depth.or(base.toc_depth),
    }
}

fn merge_pdf(child: PdfConfig, base: PdfConfig) -> PdfConfig {
    PdfConfig {
        paper: child.paper.or(base.paper),
        margin: child.margin.or(base.margin),
        font: child.font.or(base.font),
    }
}

fn merge_html(child: HtmlConfig, base: HtmlConfig) -> HtmlConfig {
    HtmlConfig {
        theme: child.theme.or(base.theme),
        search: child.search.or(base.search),
    }
}

fn merge_academic(
    child: AcademicConfig,
    base: AcademicConfig,
    cfg_dir: &Path,
    base_dir: &Path,
) -> AcademicConfig {
    AcademicConfig {
        bibliography: child
            .bibliography
            .or_else(|| rebase_opt_path(base.bibliography, cfg_dir, base_dir)),
        csl: child
            .csl
            .or_else(|| rebase_opt_path(base.csl, cfg_dir, base_dir)),
        citation_style: child.citation_style.or(base.citation_style),
        placement: child.placement.or(base.placement),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn write_tmp(content: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        f.write_all(content.as_bytes()).unwrap();
        f
    }

    // --- schema & unknown-key rejection ---

    #[test]
    fn parses_full_schema() {
        let toml = r#"
[book]
title = "My Book"
subtitle = "A subtitle"
authors = ["Alice", "Bob"]
language = "en"
identifier = "isbn:123"
direction = "ltr"
cover = "images/cover.png"
publisher = "Acme Press"
description = "A great book"
publication_date = "2024-01-01"

[build]
jobs = 4
section_pages = true
natural_sort = true
strip_numbering_from_titles = false

[input]
raw = "escape"
max_depth = 8
max_files = 1000
max_file_mib = 32
include = ["**/*.md"]
exclude = ["drafts/**"]
split_level = 2

[output]
css = "styles/custom.css"

[output.epub]
cover = "images/epub-cover.png"
css = "styles/epub.css"
toc_depth = 3

[output.pdf]
paper = "a4"
margin = "2cm"
font = "Linux Libertine"

[output.html]
theme = "dark"
search = true

[academic]
bibliography = "refs.bib"
csl = "ieee.csl"

[[filters]]
type = "lua"
path = "filters/my.lua"
"#;
        let c: Config = toml::from_str(toml).unwrap();
        assert_eq!(c.book.title.as_deref(), Some("My Book"));
        assert_eq!(c.book.subtitle.as_deref(), Some("A subtitle"));
        assert_eq!(c.book.authors, ["Alice", "Bob"]);
        assert_eq!(c.book.publisher.as_deref(), Some("Acme Press"));
        assert_eq!(c.book.publication_date.as_deref(), Some("2024-01-01"));
        assert_eq!(c.build.jobs, Some(4));
        assert_eq!(c.build.section_pages, Some(true));
        assert_eq!(c.build.natural_sort, Some(true));
        assert_eq!(c.build.strip_numbering_from_titles, Some(false));
        assert_eq!(c.input.raw.as_deref(), Some("escape"));
        assert_eq!(c.input.split_level, Some(2));
        assert_eq!(c.input.include, ["**/*.md"]);
        assert_eq!(c.input.exclude, ["drafts/**"]);
        assert_eq!(c.output.epub.toc_depth, Some(3));
        assert_eq!(c.output.pdf.paper.as_deref(), Some("a4"));
        assert_eq!(c.output.html.search, Some(true));
        assert_eq!(
            c.academic.bibliography.as_deref(),
            Some(Path::new("refs.bib"))
        );
        assert_eq!(c.filters.len(), 1);
        assert_eq!(c.filters[0].filter_type, "lua");
    }

    #[test]
    fn rejects_unknown_top_level_key() {
        assert!(toml::from_str::<Config>("[bogus]\n").is_err());
    }

    #[test]
    fn rejects_unknown_book_key() {
        assert!(toml::from_str::<Config>("[book]\ntitel=\"x\"\n").is_err());
    }

    #[test]
    fn accepts_empty_config() {
        assert!(toml::from_str::<Config>("").is_ok());
    }

    // --- expand_env ---

    #[test]
    fn expand_env_set_var() {
        // Use PATH which is guaranteed to be set on every platform.
        let path_val = std::env::var("PATH").unwrap_or_default();
        let result = expand_env("${PATH}").unwrap();
        assert_eq!(result, path_val);
        // Also test bare $VAR form.
        let result2 = expand_env("$PATH").unwrap();
        assert_eq!(result2, path_val);
    }

    #[test]
    fn expand_env_default_fallback() {
        // Use a name that is very unlikely to be set in CI.
        let result = expand_env("${WDCONV_DEFINITELY_NOT_SET_XYZ123:-fallback}").unwrap();
        assert_eq!(result, "fallback");
        let result2 = expand_env("${WDCONV_DEFINITELY_NOT_SET_XYZ123:=default_val}").unwrap();
        assert_eq!(result2, "default_val");
    }

    #[test]
    fn expand_env_missing_no_default_errors() {
        let r = expand_env("${WDCONV_DEFINITELY_NOT_SET_XYZ456}");
        assert!(r.is_err(), "expected error for missing var without default");
    }

    #[test]
    fn expand_env_dollar_escape() {
        assert_eq!(expand_env("cost is $$10").unwrap(), "cost is $10");
    }

    #[test]
    fn expand_env_unterminated_brace_errors() {
        let r = expand_env("${UNCLOSED");
        assert!(r.is_err());
    }

    // --- extends inheritance ---

    #[test]
    fn extends_child_overrides_base() {
        let base_content = r#"
[book]
title = "Base Title"
authors = ["Base Author"]
language = "fr"

[build]
jobs = 2
"#;
        let child_content_template = r#"
extends = "BASE_PATH"

[book]
title = "Child Title"
"#;

        let base_file = write_tmp(base_content);
        let child_content = child_content_template.replace(
            "BASE_PATH",
            &base_file.path().to_string_lossy().replace('\\', "/"),
        );
        let child_file = write_tmp(&child_content);

        let cfg = Config::load(child_file.path()).unwrap();
        // child title wins
        assert_eq!(cfg.book.title.as_deref(), Some("Child Title"));
        // base authors inherited
        assert_eq!(cfg.book.authors, ["Base Author"]);
        // base language inherited
        assert_eq!(cfg.book.language.as_deref(), Some("fr"));
        // base jobs inherited
        assert_eq!(cfg.build.jobs, Some(2));
    }

    #[test]
    fn extends_cycle_detected() {
        // Write two files each extending the other
        let mut f1 = NamedTempFile::new().unwrap();
        let mut f2 = NamedTempFile::new().unwrap();
        let p2 = f2.path().to_string_lossy().replace('\\', "/");
        let p1 = f1.path().to_string_lossy().replace('\\', "/");
        writeln!(f1, "extends = \"{p2}\"").unwrap();
        writeln!(f2, "extends = \"{p1}\"").unwrap();
        let err = Config::load(f1.path());
        assert!(err.is_err(), "expected cycle error");
        let msg = err.unwrap_err().to_string();
        assert!(msg.contains("cycle"), "expected 'cycle' in error: {msg}");
    }

    #[test]
    fn extends_max_depth_exceeded() {
        // Chain of 20 files (each extending the next) — exceeds MAX_EXTENDS_DEPTH (16)
        let files: Vec<_> = (0..20).map(|_| NamedTempFile::new().unwrap()).collect();
        for i in 0..19 {
            let next_path = files[i + 1].path().to_string_lossy().replace('\\', "/");
            std::fs::write(files[i].path(), format!("extends = \"{next_path}\"\n")).unwrap();
        }
        std::fs::write(files[19].path(), "").unwrap();
        let err = Config::load(files[0].path());
        assert!(err.is_err(), "expected depth error");
    }
}
