use super::config::Config;
use super::plan::{plan_chapters, plan_split_file};
use super::provider::{FsProvider, MemoryAsset, MemoryChapter, MemoryProvider};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wdconv_academic::bib::{
    BibPlacement, BibResolver, CitationClusterSpec, CitationItemSpec, ResolvedBibliography,
};
use wdconv_academic::crossref::{CrossRefMap, CrossRefMapBuilder};
use wdconv_assets::AssetStore;
use wdconv_core::text::{humanize, iso8601_utc};
use wdconv_core::{
    ChapterEntry, Diagnostic, Direction, Error, Limits, Metadata, RawPolicy, Report, Result,
    Severity,
};
use wdconv_ir::{Atom, Event, ReadOutput, Tag};
use wdconv_lua::{Filter as _, LuaFilter};
use wdconv_wasm::WasmFilter;
#[cfg(feature = "pdf")]
use wdconv_writers::pdf::compile_typst_to_pdf;
use wdconv_writers::{
    BookPlan, ChapterProvider, DocxOptions, EpubOptions, HtmlOptions, LatexOptions,
    MarkdownOptions, TypstOptions, write_docsite, write_docx, write_epub, write_latex,
    write_markdown, write_single_html, write_typst,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Epub,
    Typst,
    PandocJson,
    #[cfg(feature = "pdf")]
    Pdf,
    Docsite,
    SingleHtml,
    Markdown,
    Docx,
    Latex,
}

impl Format {
    pub fn parse(s: &str) -> Result<Format> {
        match s.to_ascii_lowercase().as_str() {
            "epub" | "epub3" => Ok(Format::Epub),
            "typst" | "typ" => Ok(Format::Typst),
            "pandoc-json" | "pandoc" | "json" => Ok(Format::PandocJson),
            #[cfg(feature = "pdf")]
            "pdf" => Ok(Format::Pdf),
            "docsite" | "site" | "chunked-html" => Ok(Format::Docsite),
            "single-html" | "html-single" | "standalone-html" => Ok(Format::SingleHtml),
            "html" | "htm" => Ok(Format::SingleHtml),
            "markdown" | "md" | "commonmark" => Ok(Format::Markdown),
            "docx" => Ok(Format::Docx),
            "latex" | "tex" => Ok(Format::Latex),
            other => Err(Error::Config(format!(
                "unknown output format `{other}` (supported: epub, typst, json, docsite, single-html, html, markdown, docx, latex{})",
                if cfg!(feature = "pdf") { ", pdf" } else { "" }
            ))),
        }
    }
    /// Resolve from an explicit `--to` or the output file's extension.
    pub fn resolve(explicit: Option<&str>, output: &Path) -> Result<Format> {
        if let Some(s) = explicit {
            let lower = s.to_ascii_lowercase();
            if lower == "html" || lower == "htm" {
                if let Some(ext) = output.extension().and_then(|e| e.to_str()) {
                    if ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm") {
                        return Ok(Format::SingleHtml);
                    }
                }
                if output.is_dir() || output.extension().is_none() {
                    return Ok(Format::Docsite);
                }
                return Ok(Format::SingleHtml);
            }
            return Format::parse(s);
        }

        if output.is_dir() {
            return Ok(Format::Docsite);
        }

        match output.extension().and_then(|e| e.to_str()) {
            Some(e) => {
                let ext_clean = e.to_ascii_lowercase();
                if ext_clean == "html" || ext_clean == "htm" {
                    Ok(Format::SingleHtml)
                } else if ext_clean == "site" || ext_clean == "docsite" {
                    Ok(Format::Docsite)
                } else if ext_clean == "md" || ext_clean == "markdown" {
                    Ok(Format::Markdown)
                } else {
                    Format::parse(e).map_err(|_| {
                        Error::Config(format!(
                            "cannot infer format from `.{e}`; pass --to epub|typst|json|html|docsite|single-html|markdown|docx|latex{}",
                            if cfg!(feature = "pdf") { "|pdf" } else { "" }
                        ))
                    })
                }
            }
            None => Err(Error::Config(
                "output has no extension; pass --to epub|typst|json|html|docsite|single-html"
                    .into(),
            )),
        }
    }
}

/// Everything `convert` needs. CLI flags are already merged over the config by the caller via
/// the `Option` fields: `Some` = CLI override.
#[derive(Debug, Clone, Default)]
pub struct ConvertOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: Option<String>,
    /// Override input reader format (e.g. `markdown`, `html`, `typst`, `pandoc`, `docx`, `epub`).
    pub input_format: Option<String>,
    pub config: Option<PathBuf>,
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub identifier: Option<String>,
    pub rtl: bool,
    pub raw: Option<String>,
    pub css: Option<PathBuf>,
    pub cover: Option<PathBuf>,
    pub toc: bool,
    /// Number of worker threads for parallel parse (None = from config or default 1, Some(0) = auto, Some(N) = N).
    pub jobs: Option<usize>,
    /// Split a single input file at headings of this level (0 = disabled, from config if None).
    pub split_level: Option<u8>,
}

#[derive(Debug)]
pub struct ConvertSummary {
    pub chapters: usize,
    pub assets: usize,
    pub bytes: u64,
    pub diagnostics: Vec<Diagnostic>,
}

impl ConvertSummary {
    pub fn warnings(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }
}

fn parse_raw(s: &str) -> Result<RawPolicy> {
    match s.to_ascii_lowercase().as_str() {
        "strip" => Ok(RawPolicy::Strip),
        "escape" => Ok(RawPolicy::Escape),
        "allow" => Ok(RawPolicy::Allow),
        other => Err(Error::Config(format!(
            "unknown raw policy `{other}` (strip|escape|allow)"
        ))),
    }
}

enum PipelineFilter {
    Lua(LuaFilter),
    Wasm(WasmFilter),
}

impl PipelineFilter {
    fn apply<'a>(&self, arena: &'a bumpalo::Bump, doc: &mut wdconv_ir::Document<'a>) -> Result<()> {
        match self {
            Self::Lua(f) => f
                .apply(arena, doc)
                .map_err(|e| Error::Write(format!("lua filter `{}` failed: {e}", f.name()))),
            Self::Wasm(f) => f
                .apply(arena, doc)
                .map_err(|e| Error::Write(format!("wasm filter `{}` failed: {e}", f.name()))),
        }
    }
}

/// Wraps a [`ChapterProvider`] to apply configured Lua/WASM filters per chapter inside a chapter arena.
struct FilteredProvider<'p, P: ChapterProvider> {
    inner: &'p P,
    filters: &'p [PipelineFilter],
    max_nesting: usize,
}

impl<P: ChapterProvider> ChapterProvider for FilteredProvider<'_, P> {
    fn with_chapter(
        &self,
        entry: &ChapterEntry,
        f: &mut dyn for<'x> FnMut(ReadOutput<'x>) -> Result<()>,
    ) -> Result<()> {
        if self.filters.is_empty() {
            return self.inner.with_chapter(entry, f);
        }
        let source = entry.source.display().to_string();
        self.inner.with_chapter(entry, &mut |out| {
            let filter_arena = bumpalo::Bump::new();
            let cloned_events = out
                .events
                .map(|res| res.map(|ev| clone_event_into(&filter_arena, ev)));
            let mut doc = wdconv_ir::build(&filter_arena, cloned_events, self.max_nesting)
                .map_err(|e| Error::Read {
                    source_name: source.clone(),
                    message: format!("filter pre-build error: {e}"),
                })?;
            for filter in self.filters {
                filter.apply(&filter_arena, &mut doc)?;
            }
            let filtered_out = ReadOutput {
                meta: out.meta,
                events: Box::new(doc.events().map(Ok)),
            };
            f(filtered_out)
        })
    }
}

fn clone_attr_into<'b>(arena: &'b bumpalo::Bump, attr: wdconv_ir::Attr<'_>) -> wdconv_ir::Attr<'b> {
    attr.and_then(|a| wdconv_ir::make_attr(arena, a.id, a.classes, a.kvs))
}

fn clone_event_into<'b>(arena: &'b bumpalo::Bump, ev: Event<'_>) -> Event<'b> {
    match ev {
        Event::End(k) => Event::End(k),
        Event::Start(tag) => Event::Start(match tag {
            Tag::Paragraph => Tag::Paragraph,
            Tag::Plain => Tag::Plain,
            Tag::Heading { level, attr } => Tag::Heading {
                level,
                attr: clone_attr_into(arena, attr),
            },
            Tag::BlockQuote => Tag::BlockQuote,
            Tag::Callout(c) => Tag::Callout(c),
            Tag::CodeBlock { lang, attr } => Tag::CodeBlock {
                lang: arena.alloc_str(lang),
                attr: clone_attr_into(arena, attr),
            },
            Tag::List { start } => Tag::List { start },
            Tag::ListItem { checked } => Tag::ListItem { checked },
            Tag::DefinitionList => Tag::DefinitionList,
            Tag::DefinitionTerm => Tag::DefinitionTerm,
            Tag::DefinitionDef => Tag::DefinitionDef,
            Tag::LineBlock => Tag::LineBlock,
            Tag::Line => Tag::Line,
            Tag::Table { aligns, attr } => Tag::Table {
                aligns: arena.alloc_slice_copy(aligns),
                attr: clone_attr_into(arena, attr),
            },
            Tag::TableHead => Tag::TableHead,
            Tag::TableBody => Tag::TableBody,
            Tag::TableFoot => Tag::TableFoot,
            Tag::TableRow => Tag::TableRow,
            Tag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            } => Tag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            },
            Tag::Caption => Tag::Caption,
            Tag::Div { attr } => Tag::Div {
                attr: clone_attr_into(arena, attr),
            },
            Tag::Figure { attr } => Tag::Figure {
                attr: clone_attr_into(arena, attr),
            },
            Tag::FootnoteDefinition { label } => Tag::FootnoteDefinition {
                label: arena.alloc_str(label),
            },
            Tag::Emphasis => Tag::Emphasis,
            Tag::Strong => Tag::Strong,
            Tag::Strikethrough => Tag::Strikethrough,
            Tag::Superscript => Tag::Superscript,
            Tag::Subscript => Tag::Subscript,
            Tag::Underline => Tag::Underline,
            Tag::SmallCaps => Tag::SmallCaps,
            Tag::Link { url, title, attr } => Tag::Link {
                url: arena.alloc_str(url),
                title: arena.alloc_str(title),
                attr: clone_attr_into(arena, attr),
            },
            Tag::Image { url, title, attr } => Tag::Image {
                url: arena.alloc_str(url),
                title: arena.alloc_str(title),
                attr: clone_attr_into(arena, attr),
            },
            Tag::Span { attr } => Tag::Span {
                attr: clone_attr_into(arena, attr),
            },
            Tag::Quoted(q) => Tag::Quoted(q),
            Tag::Ruby => Tag::Ruby,
            Tag::RubyText => Tag::RubyText,
            Tag::CiteCluster => Tag::CiteCluster,
        }),
        Event::Atom(atom) => Event::Atom(match atom {
            Atom::Text(s) => Atom::Text(arena.alloc_str(s)),
            Atom::Code { text, attr } => Atom::Code {
                text: arena.alloc_str(text),
                attr: clone_attr_into(arena, attr),
            },
            Atom::SoftBreak => Atom::SoftBreak,
            Atom::HardBreak => Atom::HardBreak,
            Atom::Rule => Atom::Rule,
            Atom::Math {
                notation,
                display,
                source,
            } => Atom::Math {
                notation,
                display,
                source: arena.alloc_str(source),
            },
            Atom::RawInline { format, text } => Atom::RawInline {
                format: arena.alloc_str(format),
                text: arena.alloc_str(text),
            },
            Atom::RawBlock { format, text } => Atom::RawBlock {
                format: arena.alloc_str(format),
                text: arena.alloc_str(text),
            },
            Atom::FootnoteReference(l) => Atom::FootnoteReference(arena.alloc_str(l)),
            Atom::Citation(c) => Atom::Citation(arena.alloc(wdconv_ir::CitationData {
                key: arena.alloc_str(c.key),
                prefix: arena.alloc_str(c.prefix),
                suffix: arena.alloc_str(c.suffix),
                locator: arena.alloc_str(c.locator),
                mode: c.mode,
            })),
        }),
    }
}

/// Pre-write index pass scanning all chapters for cross-reference anchor IDs (`fig:`, `tbl:`, `eq:`, `lst:`).
pub fn build_crossref_index(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
) -> Result<Arc<CrossRefMap>> {
    let (crossref, _) = build_academic_indices(provider, plan)?;
    Ok(crossref)
}

/// Combined pre-write index pass collecting cross-reference targets and citation clusters in one scan.
fn build_academic_indices(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
) -> Result<(Arc<CrossRefMap>, Vec<CitationClusterSpec>)> {
    let mut builder = CrossRefMapBuilder::new();
    let mut clusters = Vec::new();
    for entry in &plan.chapters {
        let chapter_file = format!("ch{:04}.xhtml", entry.index + 1);
        let source = entry.source.display().to_string();
        provider.with_chapter(entry, &mut |output| {
            let mut in_cluster = false;
            let mut cluster_items: Vec<CitationItemSpec> = Vec::new();
            let mut cluster_ordinal: usize = 0;

            for ev in output.events {
                let ev = ev.map_err(|e| Error::Read {
                    source_name: source.clone(),
                    message: e.message,
                })?;
                match &ev {
                    Event::Start(Tag::CiteCluster) => {
                        in_cluster = true;
                        cluster_items.clear();
                    }
                    Event::End(wdconv_ir::TagKind::CiteCluster) if in_cluster => {
                        in_cluster = false;
                        if !cluster_items.is_empty() {
                            clusters.push(CitationClusterSpec {
                                chapter_index: entry.index,
                                cluster_index: cluster_ordinal,
                                items: std::mem::take(&mut cluster_items),
                            });
                            cluster_ordinal += 1;
                        }
                    }
                    Event::Atom(Atom::Citation(c)) => {
                        let spec = CitationItemSpec {
                            key: c.key.to_string(),
                            prefix: c.prefix.to_string(),
                            suffix: c.suffix.to_string(),
                            locator: c.locator.to_string(),
                            mode: c.mode,
                        };
                        if in_cluster {
                            cluster_items.push(spec);
                        } else {
                            clusters.push(CitationClusterSpec {
                                chapter_index: entry.index,
                                cluster_index: cluster_ordinal,
                                items: vec![spec],
                            });
                            cluster_ordinal += 1;
                        }
                    }
                    _ => {}
                }
                let attr = match ev {
                    Event::Start(
                        Tag::Heading { attr, .. }
                        | Tag::CodeBlock { attr, .. }
                        | Tag::Table { attr, .. }
                        | Tag::Div { attr }
                        | Tag::Figure { attr }
                        | Tag::Link { attr, .. }
                        | Tag::Image { attr, .. }
                        | Tag::Span { attr },
                    )
                    | Event::Atom(Atom::Code { attr, .. }) => attr,
                    _ => None,
                };
                if let Some(a) = attr {
                    if !a.id.is_empty() {
                        builder.register(a.id, entry.index, &chapter_file);
                    }
                }
            }
            Ok(())
        })?;
    }
    Ok((Arc::new(builder.build()), clusters))
}

fn modified_now(meta: &Metadata) -> String {
    if let Some(m) = &meta.modified {
        return m.clone();
    }
    if let Some(secs) = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        return iso8601_utc(secs);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    iso8601_utc(secs)
}

pub fn convert(opts: &ConvertOptions) -> Result<ConvertSummary> {
    let report = Report::new();
    let root: PathBuf = if opts.input.is_dir() {
        opts.input.clone()
    } else {
        opts.input
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };

    // config: explicit path, else <root>/wdconv.toml if present
    let (cfg, cfg_dir) = match &opts.config {
        Some(p) => (
            Config::load(p)?,
            p.parent().map(Path::to_path_buf).unwrap_or_default(),
        ),
        None => {
            let p = root.join("wdconv.toml");
            if p.is_file() {
                (Config::load(&p)?, root.clone())
            } else {
                (Config::default(), PathBuf::new())
            }
        }
    };

    let raw = match &opts.raw {
        Some(s) => parse_raw(s)?,
        None => match &cfg.input.raw {
            Some(s) => parse_raw(s)?,
            None => RawPolicy::Strip,
        },
    };

    let limits = Limits {
        max_depth: cfg.input.max_depth.unwrap_or(16),
        max_files: cfg.input.max_files.unwrap_or(20_000),
        max_file_bytes: cfg.input.max_file_mib.unwrap_or(64) * 1024 * 1024,
        max_image_bytes: 32 * 1024 * 1024,
        max_nesting: 256,
    };

    let chapters = plan_chapters(&opts.input, &limits, &report)?;

    // If input is a single file and split_level > 0, replace single-entry plan with split plan.
    let split_level = opts.split_level.or(cfg.input.split_level).unwrap_or(0);
    let chapters = if opts.input.is_file() && split_level > 0 {
        plan_split_file(&opts.input, split_level, &limits, &report)?
    } else {
        chapters
    };

    // For `.epub` inputs, use OPF metadata as fallback below CLI and wdconv.toml.
    let epub_meta = if opts.input.is_file()
        && opts
            .input
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("epub"))
    {
        std::fs::read(&opts.input).ok().and_then(|b| {
            wdconv_readers::epub::inspect_epub_package(
                &b,
                &limits,
                &Report::new(),
                &opts.input.display().to_string(),
            )
            .ok()
            .map(|p| p.meta)
        })
    } else {
        None
    };

    // Book-level metadata: CLI overrides config overrides OPF overrides default
    let default_title = if opts.input.is_file() {
        opts.input
            .file_stem()
            .and_then(|s| s.to_str())
            .map(humanize)
            .unwrap_or_else(|| "Untitled".into())
    } else {
        root.file_name()
            .and_then(|s| s.to_str())
            .map(humanize)
            .unwrap_or_else(|| "Untitled".into())
    };
    let title = opts
        .title
        .clone()
        .or(cfg.book.title)
        .or_else(|| epub_meta.as_ref().and_then(|m| m.title.clone()))
        .unwrap_or(default_title);
    let authors = if !opts.authors.is_empty() {
        opts.authors.clone()
    } else if !cfg.book.authors.is_empty() {
        cfg.book.authors
    } else if let Some(em) = &epub_meta {
        em.authors.clone()
    } else {
        Vec::new()
    };
    let language = opts
        .language
        .clone()
        .or(cfg.book.language)
        .or_else(|| epub_meta.as_ref().and_then(|m| m.language.clone()))
        .unwrap_or_else(|| "en".into());
    let identifier = opts
        .identifier
        .clone()
        .or(cfg.book.identifier)
        .or_else(|| epub_meta.as_ref().and_then(|m| m.identifier.clone()));
    let explicit_ltr = !opts.rtl
        && cfg
            .book
            .direction
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("ltr"));
    let direction = if opts.rtl
        || cfg
            .book
            .direction
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("rtl"))
        || epub_meta
            .as_ref()
            .is_some_and(|m| m.direction == Direction::Rtl)
        || (!explicit_ltr && crate::epub::opf::is_rtl_language(&language))
    {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let mut meta = Metadata {
        title,
        authors,
        language,
        identifier,
        direction,
        modified: None,
    };
    meta.modified = Some(modified_now(&meta));

    let plan = BookPlan {
        meta: meta.clone(),
        chapters,
    };

    let docx_tracked_changes = match &cfg.input.docx_tracked_changes {
        Some(s) => wdconv_readers::DocxTrackedChanges::parse(s)?,
        None => wdconv_readers::DocxTrackedChanges::Accept,
    };
    let asciidoc_opts = wdconv_readers::AsciiDocOptions {
        allow_includes: cfg.input.asciidoc_allow_includes.unwrap_or(true),
        max_include_depth: cfg.input.asciidoc_max_include_depth.unwrap_or(16),
    };
    let ipynb_opts = wdconv_readers::IpynbOptions {
        max_output_bytes: cfg.input.ipynb_max_output_bytes.unwrap_or(4 * 1024 * 1024),
    };
    if let Some(ref fmt) = opts.input_format {
        let mut registry = wdconv_readers::ReaderRegistry::with_defaults();
        registry.register(Box::new(wdconv_pandoc::PandocReader));
        let lower = fmt.trim().to_ascii_lowercase();
        let known = lower == "docx" || lower == "epub" || registry.get_by_id(&lower).is_some();
        if !known {
            return Err(Error::Config(format!(
                "unknown input format `{fmt}` (supported: markdown, html, typst, pandoc, docx, epub)"
            )));
        }
    }

    // M18.3 / M19.3: Load configured `[[filters]]` (Lua 5.4 and sandboxed WASM filters).
    let mut lua_filters: Vec<PipelineFilter> = Vec::with_capacity(cfg.filters.len());
    for f in &cfg.filters {
        let path = if f.path.is_relative() {
            let from_cfg = cfg_dir.join(&f.path);
            if from_cfg.is_file() {
                from_cfg
            } else {
                root.join(&f.path)
            }
        } else {
            f.path.clone()
        };
        match f.filter_type.as_str() {
            "lua" => {
                let filter = LuaFilter::from_file(&path)
                    .map_err(|e| Error::Config(format!("failed to load Lua filter: {e}")))?;
                lua_filters.push(PipelineFilter::Lua(filter));
            }
            "wasm" => {
                let filter = WasmFilter::from_file(&path)
                    .map_err(|e| Error::Config(format!("failed to load WASM filter: {e}")))?;
                lua_filters.push(PipelineFilter::Wasm(filter));
            }
            other => {
                return Err(Error::Config(format!(
                    "unsupported filter type `{other}` (expected `lua` or `wasm`)"
                )));
            }
        }
    }

    // M20.2: Pre-write cross-reference index pass (uses isolated assets/report to avoid duplicate diagnostics).
    let index_assets = AssetStore::new();
    let index_report = Report::new();
    let index_fs = FsProvider {
        root: &root,
        assets: &index_assets,
        report: &index_report,
        limits: &limits,
        raw,
        docx_tracked_changes,
        asciidoc: asciidoc_opts,
        ipynb: ipynb_opts,
        input_format: opts.input_format.as_deref(),
    };
    let index_provider = FilteredProvider {
        inner: &index_fs,
        filters: &lua_filters,
        max_nesting: limits.max_nesting,
    };
    let (crossref, cite_clusters) = build_academic_indices(&index_provider, &plan)?;

    // M21: Resolve bibliography & citations when `[academic].bibliography` is configured.
    let bibliography: Option<Arc<ResolvedBibliography>> =
        if let Some(bib_rel) = &cfg.academic.bibliography {
            let bib_path = if bib_rel.is_relative() {
                let from_cfg = cfg_dir.join(bib_rel);
                if from_cfg.is_file() {
                    from_cfg
                } else {
                    root.join(bib_rel)
                }
            } else {
                bib_rel.clone()
            };
            let csl_path = cfg.academic.csl.as_ref().map(|p| {
                if p.is_relative() {
                    let from_cfg = cfg_dir.join(p);
                    if from_cfg.is_file() {
                        from_cfg
                    } else {
                        root.join(p)
                    }
                } else {
                    p.clone()
                }
            });
            let resolver = BibResolver::from_files(
                &bib_path,
                csl_path.as_deref(),
                cfg.academic.citation_style.as_deref(),
            )
            .map_err(|e| Error::Config(e.to_string()))?;
            let placement = BibPlacement::parse(cfg.academic.placement.as_deref())
                .map_err(|e| Error::Config(e.to_string()))?;
            let resolved = resolver.resolve(&cite_clusters, placement);
            for (ch_idx, key) in resolved.unknown_keys() {
                let src = plan
                    .chapters
                    .get(*ch_idx)
                    .map(|c| c.source.display().to_string())
                    .unwrap_or_default();
                report.warn(
                    "citation-unknown",
                    &src,
                    format!("unknown citation key `{key}`"),
                );
            }
            Some(Arc::new(resolved))
        } else {
            None
        };

    let assets = AssetStore::new();
    let fs_provider = FsProvider {
        root: &root,
        assets: &assets,
        report: &report,
        limits: &limits,
        raw,
        docx_tracked_changes,
        asciidoc: asciidoc_opts,
        ipynb: ipynb_opts,
        input_format: opts.input_format.as_deref(),
    };
    let provider = FilteredProvider {
        inner: &fs_provider,
        filters: &lua_filters,
        max_nesting: limits.max_nesting,
    };

    // Format & temporary sink in the target directory (atomic rename)
    let format = Format::resolve(opts.format.as_deref(), &opts.output)?;
    let out_dir = opts.output.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(out_dir).map_err(|e| Error::io(out_dir, e))?;

    if format == Format::Docsite {
        let tmp_dir = out_dir.join(format!(
            ".wdconv-tmp-docsite-{}-{}",
            std::process::id(),
            opts.output
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("site")
        ));
        if tmp_dir.exists() {
            let _ = std::fs::remove_dir_all(&tmp_dir);
        }

        let css = match &opts.css {
            Some(p) => Some(std::fs::read_to_string(p).map_err(|e| Error::io(p, e))?),
            None => match &cfg.output.css {
                Some(rel) => {
                    let p = cfg_dir.join(rel);
                    Some(std::fs::read_to_string(&p).map_err(|e| Error::io(&p, e))?)
                }
                None => None,
            },
        };

        let html_opts = HtmlOptions {
            custom_css: css,
            theme: cfg.output.html.theme.clone(),
            search: cfg.output.html.search.unwrap_or(true),
            raw,
            highlight: cfg.output.highlight.unwrap_or(true),
            highlight_theme: cfg.output.highlight_theme.clone(),
            crossref: Some(Arc::clone(&crossref)),
            bibliography: bibliography.clone(),
        };

        let summary = write_docsite(&provider, &plan, &assets, &html_opts, &report, &tmp_dir)?;

        if opts.output.exists() {
            if opts.output.is_dir() {
                let _ = std::fs::remove_dir_all(&opts.output);
            } else {
                let _ = std::fs::remove_file(&opts.output);
            }
        }
        std::fs::rename(&tmp_dir, &opts.output).map_err(|e| {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            Error::io(&opts.output, e)
        })?;

        return Ok(ConvertSummary {
            chapters: summary.chapters,
            assets: summary.assets,
            bytes: summary.bytes,
            diagnostics: report.into_diagnostics(),
        });
    }

    let tmp_path = out_dir.join(format!(
        ".wdconv-tmp-{}-{}",
        std::process::id(),
        opts.output
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("out")
    ));
    let sink = File::create(&tmp_path).map_err(|e| Error::io(&tmp_path, e))?;
    let mut writer = BufWriter::new(sink);

    let summary = match format {
        Format::Docsite => unreachable!(),
        Format::SingleHtml => {
            let css = match &opts.css {
                Some(p) => Some(std::fs::read_to_string(p).map_err(|e| Error::io(p, e))?),
                None => match &cfg.output.css {
                    Some(rel) => {
                        let p = cfg_dir.join(rel);
                        Some(std::fs::read_to_string(&p).map_err(|e| Error::io(&p, e))?)
                    }
                    None => None,
                },
            };
            let html_opts = HtmlOptions {
                custom_css: css,
                theme: cfg.output.html.theme.clone(),
                search: cfg.output.html.search.unwrap_or(true),
                raw,
                highlight: cfg.output.highlight.unwrap_or(true),
                highlight_theme: cfg.output.highlight_theme.clone(),
                crossref: Some(Arc::clone(&crossref)),
                bibliography: bibliography.clone(),
            };
            write_single_html(&provider, &plan, &assets, &html_opts, &report, &mut writer)?
        }
        Format::Epub => {
            let css = match &opts.css {
                Some(p) => Some(std::fs::read_to_string(p).map_err(|e| Error::io(p, e))?),
                None => match &cfg.output.css {
                    Some(rel) => {
                        let p = cfg_dir.join(rel);
                        Some(std::fs::read_to_string(&p).map_err(|e| Error::io(&p, e))?)
                    }
                    None => None,
                },
            };
            let cover_path = if let Some(p) = &opts.cover {
                if p.is_relative() {
                    let joined = root.join(p);
                    if joined.is_file() {
                        Some(joined)
                    } else {
                        Some(p.clone())
                    }
                } else {
                    Some(p.clone())
                }
            } else if let Some(p) = &cfg.book.cover {
                if p.is_relative() {
                    let joined = cfg_dir.join(p);
                    if joined.is_file() {
                        Some(joined)
                    } else {
                        Some(p.clone())
                    }
                } else {
                    Some(p.clone())
                }
            } else {
                ["png", "jpg", "jpeg", "webp", "svg", "gif"]
                    .iter()
                    .map(|ext| root.join(format!("cover.{ext}")))
                    .find(|p| p.is_file())
            };

            let cover_image_name = if let Some(cp) = &cover_path {
                if cp.is_file() {
                    match assets.register_file(cp, limits.max_image_bytes) {
                        Ok(url) => wdconv_assets::strip_scheme(&url).map(|s| s.to_string()),
                        Err(e) => {
                            report.warn(
                                "cover-error",
                                &cp.display().to_string(),
                                format!("failed to register cover: {e}"),
                            );
                            None
                        }
                    }
                } else {
                    report.warn(
                        "cover-not-found",
                        &cp.display().to_string(),
                        format!("cover image not found: {}", cp.display()),
                    );
                    None
                }
            } else {
                None
            };

            let jobs = opts.jobs.or(cfg.build.jobs).unwrap_or(1);

            let epub_opts = EpubOptions {
                custom_css: css,
                raw,
                modified: meta.modified.clone().unwrap_or_default(),
                cover_image: cover_image_name,
                jobs,
                highlight: cfg.output.highlight.unwrap_or(true),
                highlight_theme: cfg.output.highlight_theme.clone(),
                crossref: Some(Arc::clone(&crossref)),
                bibliography: bibliography.clone(),
            };
            write_epub(&provider, &plan, &assets, &epub_opts, &report, &mut writer)?
        }
        Format::Typst => {
            let jobs = opts.jobs.or(cfg.build.jobs).unwrap_or(1);
            let typst_opts = TypstOptions {
                raw,
                asset_prefix: "assets/".into(),
                toc: opts.toc,
                jobs,
                crossref: Some(Arc::clone(&crossref)),
                bibliography: bibliography.clone(),
            };
            write_typst(&provider, &plan, &assets, &typst_opts, &report, &mut writer)?
        }
        Format::PandocJson => {
            use wdconv_writers::Writer;
            let pandoc_writer = wdconv_pandoc::PandocWriter;
            pandoc_writer.write(&provider, &plan, &assets, &report, &mut writer)?
        }
        Format::Markdown => {
            let md_opts = MarkdownOptions {
                raw,
                pandoc_attrs: true,
                asset_prefix: "images/".into(),
                crossref: Some(Arc::clone(&crossref)),
            };
            write_markdown(&provider, &plan, &assets, &md_opts, &report, &mut writer)?
        }
        Format::Docx => {
            let jobs = opts.jobs.or(cfg.build.jobs).unwrap_or(1);
            let docx_opts = DocxOptions {
                raw,
                toc: cfg
                    .output
                    .docx
                    .as_ref()
                    .and_then(|d| d.toc)
                    .unwrap_or(opts.toc),
                modified: meta.modified.clone().unwrap_or_default(),
                jobs,
                crossref: Some(Arc::clone(&crossref)),
            };
            write_docx(&provider, &plan, &assets, &docx_opts, &report, &mut writer)?
        }
        Format::Latex => {
            let doc_class = cfg
                .output
                .latex
                .as_ref()
                .and_then(|l| l.class.clone())
                .unwrap_or_else(|| "article".into());
            let latex_opts = LatexOptions {
                document_class: doc_class,
                raw,
                toc: opts.toc,
                crossref: Some(Arc::clone(&crossref)),
            };
            write_latex(&provider, &plan, &assets, &latex_opts, &report, &mut writer)?
        }
        #[cfg(feature = "pdf")]
        Format::Pdf => {
            // Step 1: render the book to Typst source (reuses M07 writer).
            let jobs = opts.jobs.or(cfg.build.jobs).unwrap_or(1);
            let typst_opts = TypstOptions {
                raw,
                asset_prefix: "assets/".into(),
                toc: opts.toc,
                jobs,
                crossref: Some(Arc::clone(&crossref)),
                bibliography: bibliography.clone(),
            };
            let mut typst_buf: Vec<u8> = Vec::new();
            write_typst(
                &provider,
                &plan,
                &assets,
                &typst_opts,
                &report,
                &mut typst_buf,
            )?;
            let typst_source = String::from_utf8(typst_buf)
                .map_err(|_| Error::Write("Typst output was not valid UTF-8".into()))?;

            // Step 2: compile Typst → PDF (hermetic World; SOURCE_DATE_EPOCH for determinism).
            let epoch = std::env::var("SOURCE_DATE_EPOCH")
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok());
            let pdf_bytes = compile_typst_to_pdf(&typst_source, epoch)?;

            // Step 3: write the PDF bytes into the temp sink.
            use std::io::Write as _;
            writer
                .write_all(&pdf_bytes)
                .map_err(|e| Error::Write(e.to_string()))?;

            // Return a WriteSummary-compatible value from the typst write.
            // We rebuild it because compile_typst_to_pdf returns raw bytes.
            wdconv_writers::WriteSummary {
                chapters: plan.chapters.len(),
                assets: assets.list().len(),
                bytes: pdf_bytes.len() as u64,
            }
        }
    };

    drop(writer);
    std::fs::rename(&tmp_path, &opts.output).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        Error::io(&opts.output, e)
    })?;

    if (format == Format::Typst
        || format == Format::SingleHtml
        || format == Format::Markdown
        || format == Format::Latex)
        && summary.assets > 0
    {
        let adir = if format == Format::Markdown {
            out_dir.join("images")
        } else {
            out_dir.join("assets")
        };
        std::fs::create_dir_all(&adir).map_err(|e| Error::io(&adir, e))?;
        for a in assets.list() {
            let dest = adir.join(&a.name);
            let mut r = AssetStore::open(&a)?;
            let mut w = File::create(&dest).map_err(|e| Error::io(&dest, e))?;
            std::io::copy(&mut r, &mut w).map_err(|e| Error::io(&dest, e))?;
        }
    }

    Ok(ConvertSummary {
        chapters: summary.chapters,
        assets: summary.assets,
        bytes: summary.bytes,
        diagnostics: report.into_diagnostics(),
    })
}

/// Result of running a Lua or WASM filter against a synthetic IR sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterTestReport {
    /// Filter runtime kind (`"lua"` or `"wasm"`).
    pub filter_kind: &'static str,
    /// Line-oriented IR event dump before applying the filter.
    pub before_ir: String,
    /// Line-oriented IR event dump after applying the filter.
    pub after_ir: String,
    /// Whether the filter modified the IR.
    pub changed: bool,
}

/// Runs a `.lua` or `.wasm` filter on a synthetic IR sample document and returns
/// before/after IR dumps for inspection by `wdconv filter test`.
pub fn test_filter_on_sample(filter_path: &Path) -> Result<FilterTestReport> {
    if !filter_path.is_file() {
        return Err(Error::Config(format!(
            "filter file does not exist: {}",
            filter_path.display()
        )));
    }
    let ext = filter_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (filter_kind, filter) = match ext.as_str() {
        "lua" => {
            let f = LuaFilter::from_file(filter_path)
                .map_err(|e| Error::Config(format!("failed to load Lua filter: {e}")))?;
            ("lua", PipelineFilter::Lua(f))
        }
        "wasm" => {
            let f = WasmFilter::from_file(filter_path)
                .map_err(|e| Error::Config(format!("failed to load WASM filter: {e}")))?;
            ("wasm", PipelineFilter::Wasm(f))
        }
        _ => {
            return Err(Error::Config(format!(
                "unsupported filter extension for `{}` (expected `.lua` or `.wasm`)",
                filter_path.display()
            )));
        }
    };

    let arena = bumpalo::Bump::new();
    let sample_events: Vec<std::result::Result<Event<'_>, wdconv_ir::StreamError>> = vec![
        Ok(Event::Start(Tag::Heading {
            level: 1,
            attr: None,
        })),
        Ok(Event::Atom(Atom::Text("Sample Chapter"))),
        Ok(Event::End(wdconv_ir::TagKind::Heading)),
        Ok(Event::Start(Tag::Paragraph)),
        Ok(Event::Atom(Atom::Text("Hello "))),
        Ok(Event::Start(Tag::Emphasis)),
        Ok(Event::Atom(Atom::Text("world"))),
        Ok(Event::End(wdconv_ir::TagKind::Emphasis)),
        Ok(Event::Atom(Atom::Text(" and "))),
        Ok(Event::Start(Tag::Strong)),
        Ok(Event::Atom(Atom::Text("sample"))),
        Ok(Event::End(wdconv_ir::TagKind::Strong)),
        Ok(Event::Atom(Atom::Text(" text."))),
        Ok(Event::End(wdconv_ir::TagKind::Paragraph)),
        Ok(Event::Start(Tag::CodeBlock {
            lang: "rust",
            attr: None,
        })),
        Ok(Event::Atom(Atom::Text("fn main() {}"))),
        Ok(Event::End(wdconv_ir::TagKind::CodeBlock)),
        Ok(Event::Start(Tag::List { start: None })),
        Ok(Event::Start(Tag::ListItem { checked: None })),
        Ok(Event::Start(Tag::Plain)),
        Ok(Event::Atom(Atom::Text("First item"))),
        Ok(Event::End(wdconv_ir::TagKind::Plain)),
        Ok(Event::End(wdconv_ir::TagKind::ListItem)),
        Ok(Event::Start(Tag::ListItem { checked: None })),
        Ok(Event::Start(Tag::Plain)),
        Ok(Event::Atom(Atom::Text("Second item"))),
        Ok(Event::End(wdconv_ir::TagKind::Plain)),
        Ok(Event::End(wdconv_ir::TagKind::ListItem)),
        Ok(Event::End(wdconv_ir::TagKind::List)),
    ];

    let mut doc = wdconv_ir::build(&arena, sample_events, 32)
        .map_err(|e| Error::Write(format!("failed to build synthetic IR sample: {e}")))?;

    let before_ir = format_doc_events(&doc);
    filter.apply(&arena, &mut doc)?;
    let after_ir = format_doc_events(&doc);
    let changed = before_ir != after_ir;

    Ok(FilterTestReport {
        filter_kind,
        before_ir,
        after_ir,
        changed,
    })
}

fn format_doc_events(doc: &wdconv_ir::Document<'_>) -> String {
    doc.events()
        .map(|ev| format!("{ev:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Options for pure in-memory conversion via [`convert_in_memory`].
#[derive(Debug, Clone, Default)]
pub struct InMemoryOptions {
    pub output_format: String,
    pub input_format: Option<String>,
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub identifier: Option<String>,
    pub rtl: bool,
    pub raw: Option<String>,
    pub custom_css: Option<String>,
    pub toc: bool,
    pub jobs: Option<usize>,
}

/// Output produced by [`convert_in_memory`].
#[derive(Debug)]
pub struct InMemoryOutput {
    pub bytes: Vec<u8>,
    pub chapters: usize,
    pub assets: usize,
    pub diagnostics: Vec<Diagnostic>,
}

/// Convert in-memory chapters and assets to output bytes without touching the filesystem.
pub fn convert_in_memory(
    chapters: &[MemoryChapter],
    in_assets: &[MemoryAsset],
    opts: &InMemoryOptions,
) -> Result<InMemoryOutput> {
    if chapters.is_empty() {
        return Err(Error::Config("no chapters provided".into()));
    }

    let format = Format::parse(&opts.output_format)?;
    if format == Format::Docsite {
        return Err(Error::Config(
            "docsite output requires a directory path; use convert()".into(),
        ));
    }

    if let Some(ref fmt) = opts.input_format {
        let mut registry = wdconv_readers::ReaderRegistry::with_defaults();
        registry.register(Box::new(wdconv_pandoc::PandocReader));
        let lower = fmt.trim().to_ascii_lowercase();
        let known = lower == "docx" || lower == "epub" || registry.get_by_id(&lower).is_some();
        if !known {
            return Err(Error::Config(format!(
                "unknown input format `{fmt}` (supported: markdown, html, typst, asciidoc, ipynb, pandoc, docx, epub)"
            )));
        }
    }

    let limits = Limits::default();
    let report = Report::new();
    let raw = match opts.raw.as_deref() {
        Some(s) => parse_raw(s)?,
        None => RawPolicy::Strip,
    };

    let mut entries: Vec<ChapterEntry> = chapters
        .iter()
        .enumerate()
        .map(|(index, ch)| {
            let dirs: Vec<String> = ch
                .path
                .parent()
                .map(|p| {
                    p.components()
                        .filter_map(|c| match c {
                            std::path::Component::Normal(s) => {
                                Some(s.to_string_lossy().into_owned())
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let stem = ch
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("chapter")
                .to_string();
            ChapterEntry {
                index,
                source: ch.path.clone(),
                dirs,
                stem,
                byte_range: None,
            }
        })
        .collect();

    entries.sort_by(|a, b| {
        for (x, y) in a.dirs.iter().zip(&b.dirs) {
            let o = wdconv_core::text::natural_cmp(x, y);
            if o != std::cmp::Ordering::Equal {
                return o;
            }
        }
        a.dirs
            .len()
            .cmp(&b.dirs.len())
            .then_with(|| wdconv_core::text::natural_cmp(&a.stem, &b.stem))
    });
    for (idx, e) in entries.iter_mut().enumerate() {
        e.index = idx;
    }

    let language = opts.language.clone().unwrap_or_else(|| "en".to_string());
    let direction = if opts.rtl || crate::epub::opf::is_rtl_language(&language) {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let title = opts
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            entries
                .first()
                .map(|e| humanize(&e.stem))
                .unwrap_or_else(|| "Untitled Book".to_string())
        });
    let authors = if opts.authors.is_empty() {
        vec!["Unknown".to_string()]
    } else {
        opts.authors.clone()
    };

    let mut meta = Metadata {
        title,
        authors,
        language,
        identifier: opts.identifier.clone(),
        direction,
        modified: None,
    };
    meta.modified = Some(modified_now(&meta));
    let plan = BookPlan {
        meta: meta.clone(),
        chapters: entries,
    };

    let assets = AssetStore::new();
    let mut cover_image_name: Option<String> = None;
    for asset in in_assets {
        let ext = asset
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin");
        match assets.register_bytes(asset.bytes.clone(), ext, limits.max_image_bytes) {
            Ok(url) => {
                if cover_image_name.is_none()
                    && asset
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("cover"))
                {
                    cover_image_name = wdconv_assets::strip_scheme(&url).map(str::to_string);
                }
            }
            Err(e) => {
                report.warn(
                    "asset-rejected",
                    &asset.path.display().to_string(),
                    e.to_string(),
                );
            }
        }
    }

    let chapter_map: HashMap<PathBuf, &[u8]> = chapters
        .iter()
        .map(|c| (c.path.clone(), c.content.as_slice()))
        .collect();
    let root = Path::new(".");
    let provider = MemoryProvider {
        chapters: chapter_map,
        root,
        assets: &assets,
        report: &report,
        limits: &limits,
        raw,
        docx_tracked_changes: wdconv_readers::DocxTrackedChanges::Accept,
        ipynb: wdconv_readers::IpynbOptions::default(),
        input_format: opts.input_format.as_deref(),
    };

    let (crossref, _cites) = build_academic_indices(&provider, &plan)?;
    let jobs = opts.jobs.unwrap_or(1);
    let mut cursor = Cursor::new(Vec::new());

    let summary = match format {
        Format::Docsite => unreachable!(),
        Format::SingleHtml => {
            let html_opts = HtmlOptions {
                custom_css: opts.custom_css.clone(),
                theme: None,
                search: true,
                raw,
                highlight: true,
                highlight_theme: None,
                crossref: Some(Arc::clone(&crossref)),
                bibliography: None,
            };
            write_single_html(&provider, &plan, &assets, &html_opts, &report, &mut cursor)?
        }
        Format::Epub => {
            let epub_opts = EpubOptions {
                custom_css: opts.custom_css.clone(),
                raw,
                modified: meta.modified.clone().unwrap_or_default(),
                cover_image: cover_image_name,
                jobs,
                highlight: true,
                highlight_theme: None,
                crossref: Some(Arc::clone(&crossref)),
                bibliography: None,
            };
            write_epub(&provider, &plan, &assets, &epub_opts, &report, &mut cursor)?
        }
        Format::Typst => {
            let typst_opts = TypstOptions {
                raw,
                asset_prefix: "assets/".into(),
                toc: opts.toc,
                jobs,
                crossref: Some(Arc::clone(&crossref)),
                bibliography: None,
            };
            write_typst(&provider, &plan, &assets, &typst_opts, &report, &mut cursor)?
        }
        Format::PandocJson => {
            use wdconv_writers::Writer;
            let pandoc_writer = wdconv_pandoc::PandocWriter;
            pandoc_writer.write(&provider, &plan, &assets, &report, &mut cursor)?
        }
        Format::Markdown => {
            let md_opts = MarkdownOptions {
                raw,
                pandoc_attrs: true,
                asset_prefix: "images/".into(),
                crossref: Some(Arc::clone(&crossref)),
            };
            write_markdown(&provider, &plan, &assets, &md_opts, &report, &mut cursor)?
        }
        Format::Docx => {
            let docx_opts = DocxOptions {
                raw,
                toc: opts.toc,
                modified: meta.modified.clone().unwrap_or_default(),
                jobs,
                crossref: Some(Arc::clone(&crossref)),
            };
            write_docx(&provider, &plan, &assets, &docx_opts, &report, &mut cursor)?
        }
        Format::Latex => {
            let latex_opts = LatexOptions {
                document_class: "article".into(),
                raw,
                toc: opts.toc,
                crossref: Some(Arc::clone(&crossref)),
            };
            write_latex(&provider, &plan, &assets, &latex_opts, &report, &mut cursor)?
        }
        #[cfg(feature = "pdf")]
        Format::Pdf => {
            let typst_opts = TypstOptions {
                raw,
                asset_prefix: "assets/".into(),
                toc: opts.toc,
                jobs,
                crossref: Some(Arc::clone(&crossref)),
                bibliography: None,
            };
            let mut typ_buf = Cursor::new(Vec::new());
            let typ_summary = write_typst(
                &provider,
                &plan,
                &assets,
                &typst_opts,
                &report,
                &mut typ_buf,
            )?;
            let typ_src = String::from_utf8(typ_buf.into_inner())
                .map_err(|e| Error::Write(format!("typst output was not valid UTF-8: {e}")))?;
            let epoch = std::env::var("SOURCE_DATE_EPOCH")
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok());
            let pdf_bytes = compile_typst_to_pdf(&typ_src, epoch)?;
            return Ok(InMemoryOutput {
                chapters: typ_summary.chapters,
                assets: typ_summary.assets,
                bytes: pdf_bytes,
                diagnostics: report.into_diagnostics(),
            });
        }
    };

    Ok(InMemoryOutput {
        bytes: cursor.into_inner(),
        chapters: summary.chapters,
        assets: summary.assets,
        diagnostics: report.into_diagnostics(),
    })
}
