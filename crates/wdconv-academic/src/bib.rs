//! CSL bibliography loading and citation resolution engine (M21).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use citationberg::taxonomy::Locator;
use citationberg::{IndependentStyle, Locale, Style};
use hayagriva::archive::{self, ArchivedStyle};
use hayagriva::io::{from_biblatex_str, from_yaml_str};
use hayagriva::{
    BibliographyDriver, BibliographyRequest, BufWriteFormat, CitationItem, CitationRequest,
    CitePurpose, ElemChildren, Entry, Library, LocatorPayload, SpecificLocator,
};
use thiserror::Error;
use wdconv_core::text::xml_text;
use wdconv_ir::CitationMode;

/// Shared decoded CSL locales (parsed from embedded CBOR once per process).
static DEFAULT_LOCALES: LazyLock<Arc<Vec<Locale>>> = LazyLock::new(|| Arc::new(archive::locales()));

/// Maximum allowed YAML bibliography byte length (8 MiB).
///
/// Temporary mitigation for Issue #28 (`hayagriva` -> `serde_yaml` -> `unsafe-libyaml` /
/// `yaml-rust` unmaintained advisories) to bound untrusted YAML input before parsing.
pub const MAX_YAML_BIB_BYTES: usize = 8 * 1024 * 1024;

/// Errors produced by bibliography loading or CSL style resolution.
#[derive(Debug, Error)]
pub enum BibError {
    #[error("failed to read bibliography or style file `{path}`: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse BibLaTeX bibliography: {0}")]
    BibParse(String),
    #[error("failed to parse YAML bibliography: {0}")]
    YamlParse(String),
    #[error("YAML bibliography exceeds size limit ({size} bytes > {max} bytes)")]
    YamlTooLarge { size: usize, max: usize },
    #[error("failed to parse CSL style XML: {0}")]
    CslParse(String),
    #[error("unknown built-in CSL style `{0}`")]
    UnknownStyle(String),
    #[error("dependent CSL style `{0}` could not be resolved to an independent style")]
    DependentStyle(String),
    #[error("unknown bibliography placement `{0}` (expected `book` or `chapter`)")]
    InvalidPlacement(String),
}

/// Where the generated bibliography is placed in multi-chapter outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BibPlacement {
    /// One bibliography section/chapter at the end of the book (default).
    #[default]
    Book,
    /// A bibliography section at the end of each chapter that contains citations.
    Chapter,
}

impl BibPlacement {
    /// Parse `"book"` or `"chapter"` (defaults to `Book` when `None`).
    pub fn parse(value: Option<&str>) -> Result<Self, BibError> {
        match value.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("book") => Ok(Self::Book),
            Some("chapter") => Ok(Self::Chapter),
            Some(other) => Err(BibError::InvalidPlacement(other.to_string())),
        }
    }
}

/// Resolve a CSL [`IndependentStyle`] from an explicit `.csl` file path, a built-in
/// style name (e.g. `"chicago-author-date"`, `"apa"`, `"ieee"`), or the default
/// (`chicago-author-date`).
pub fn resolve_style(
    csl_path: Option<&Path>,
    style_name: Option<&str>,
) -> Result<IndependentStyle, BibError> {
    if let Some(path) = csl_path {
        let xml = std::fs::read_to_string(path).map_err(|source| BibError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let parsed = Style::from_xml(&xml).map_err(|e| BibError::CslParse(e.to_string()))?;
        return unwrap_independent(parsed, &path.display().to_string());
    }

    let name = style_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("chicago-author-date");
    let archived =
        ArchivedStyle::by_name(name).ok_or_else(|| BibError::UnknownStyle(name.to_string()))?;
    unwrap_independent(archived.get(), name)
}

fn parse_yaml_bounded(yaml_src: &str) -> Result<Library, BibError> {
    if yaml_src.len() > MAX_YAML_BIB_BYTES {
        return Err(BibError::YamlTooLarge {
            size: yaml_src.len(),
            max: MAX_YAML_BIB_BYTES,
        });
    }
    from_yaml_str(yaml_src).map_err(|e| BibError::YamlParse(e.to_string()))
}

fn unwrap_independent(style: Style, label: &str) -> Result<IndependentStyle, BibError> {
    match style {
        Style::Independent(ind) => Ok(ind),
        Style::Dependent(dep) => {
            if let Some(slug) = dep.parent_link.href.rsplit('/').next() {
                if let Some(archived) = ArchivedStyle::by_name(slug) {
                    if let Style::Independent(ind) = archived.get() {
                        return Ok(ind);
                    }
                }
            }
            Err(BibError::DependentStyle(label.to_string()))
        }
    }
}

/// Loaded bibliography database paired with a resolved CSL style and locale table.
#[derive(Debug, Clone)]
pub struct BibResolver {
    library: Library,
    style: IndependentStyle,
    locales: Arc<Vec<Locale>>,
}

impl BibResolver {
    /// Load a BibLaTeX/BibTeX string with an optional built-in CSL style name.
    pub fn from_biblatex_str(bib_src: &str, style_name: Option<&str>) -> Result<Self, BibError> {
        let library = from_biblatex_str(bib_src).map_err(|errs| {
            let msg = errs
                .into_iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            BibError::BibParse(msg)
        })?;
        let style = resolve_style(None, style_name)?;
        Ok(Self {
            library,
            style,
            locales: Arc::clone(&DEFAULT_LOCALES),
        })
    }

    /// Load a Hayagriva YAML bibliography string with an optional built-in CSL style name.
    pub fn from_yaml_str(yaml_src: &str, style_name: Option<&str>) -> Result<Self, BibError> {
        let library = parse_yaml_bounded(yaml_src)?;
        let style = resolve_style(None, style_name)?;
        Ok(Self {
            library,
            style,
            locales: Arc::clone(&DEFAULT_LOCALES),
        })
    }

    /// Load a bibliography file (`.bib`, `.yml`, or `.yaml`) and optional `.csl` file.
    pub fn from_files(
        bib_path: &Path,
        csl_path: Option<&Path>,
        style_name: Option<&str>,
    ) -> Result<Self, BibError> {
        let ext = bib_path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let is_yaml = matches!(ext.as_deref(), Some("yml" | "yaml"));
        if is_yaml {
            let meta = std::fs::metadata(bib_path).map_err(|source| BibError::Io {
                path: bib_path.display().to_string(),
                source,
            })?;
            if meta.len() > MAX_YAML_BIB_BYTES as u64 {
                return Err(BibError::YamlTooLarge {
                    size: usize::try_from(meta.len()).unwrap_or(usize::MAX),
                    max: MAX_YAML_BIB_BYTES,
                });
            }
        }
        let raw = std::fs::read_to_string(bib_path).map_err(|source| BibError::Io {
            path: bib_path.display().to_string(),
            source,
        })?;
        let library = if is_yaml {
            parse_yaml_bounded(&raw)?
        } else {
            from_biblatex_str(&raw).map_err(|errs| {
                let msg = errs
                    .into_iter()
                    .map(|e| e.to_string())
                    .collect::<Vec<_>>()
                    .join("; ");
                BibError::BibParse(msg)
            })?
        };
        let style = resolve_style(csl_path, style_name)?;
        Ok(Self {
            library,
            style,
            locales: Arc::clone(&DEFAULT_LOCALES),
        })
    }

    /// Look up a bibliography entry by citation key.
    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.library.get(key)
    }

    /// Number of entries in the loaded bibliography.
    pub fn len(&self) -> usize {
        self.library.len()
    }

    /// Returns `true` if the bibliography contains no entries.
    pub fn is_empty(&self) -> bool {
        self.library.is_empty()
    }

    /// Access the underlying Hayagriva [`Library`].
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// Access the resolved CSL [`IndependentStyle`].
    pub fn style(&self) -> &IndependentStyle {
        &self.style
    }

    /// Access the CSL locale definitions.
    pub fn locales(&self) -> &[Locale] {
        &self.locales
    }

    /// Resolve all citation clusters across chapters and generate sorted bibliography entries.
    pub fn resolve(
        &self,
        clusters: &[CitationClusterSpec],
        placement: BibPlacement,
    ) -> ResolvedBibliography {
        match placement {
            BibPlacement::Book => self.resolve_book(clusters),
            BibPlacement::Chapter => self.resolve_per_chapter(clusters),
        }
    }

    fn resolve_book(&self, clusters: &[CitationClusterSpec]) -> ResolvedBibliography {
        let mut out = ResolvedBibliography {
            placement: BibPlacement::Book,
            ..Default::default()
        };
        let (rendered_map, entries) = self.run_driver(clusters, &mut out.unknown_keys);
        out.clusters = rendered_map;
        out.book_entries = entries;
        out
    }

    fn resolve_per_chapter(&self, clusters: &[CitationClusterSpec]) -> ResolvedBibliography {
        let mut out = ResolvedBibliography {
            placement: BibPlacement::Chapter,
            ..Default::default()
        };
        let mut by_chapter: HashMap<usize, Vec<&CitationClusterSpec>> = HashMap::new();
        for c in clusters {
            by_chapter.entry(c.chapter_index).or_default().push(c);
        }
        let mut chapter_ids: Vec<usize> = by_chapter.keys().copied().collect();
        chapter_ids.sort_unstable();
        for ch_idx in chapter_ids {
            let ch_clusters: Vec<CitationClusterSpec> =
                by_chapter[&ch_idx].iter().map(|c| (*c).clone()).collect();
            let (rendered_map, entries) = self.run_driver(&ch_clusters, &mut out.unknown_keys);
            out.clusters.extend(rendered_map);
            if !entries.is_empty() {
                out.chapter_entries.insert(ch_idx, entries);
            }
        }
        out
    }

    fn run_driver(
        &self,
        clusters: &[CitationClusterSpec],
        unknown_out: &mut Vec<(usize, String)>,
    ) -> (HashMap<(usize, usize), RenderedCite>, Vec<RenderedBibEntry>) {
        let mut driver: BibliographyDriver<'_, Entry> = BibliographyDriver::new();
        // Track each cluster's position in `driver` (if at least one key resolved) or fallback.
        enum ClusterSlot {
            Driven {
                keys: Vec<String>,
                unknown_keys: Vec<String>,
                prefix: String,
                suffix: String,
                suppress_author_single: bool,
            },
            AllUnknown {
                keys: Vec<String>,
                unknown_keys: Vec<String>,
            },
        }

        let mut slots: Vec<((usize, usize), ClusterSlot)> = Vec::with_capacity(clusters.len());

        for cluster in clusters {
            let mut items = Vec::new();
            let mut keys = Vec::new();
            let mut unknown_keys = Vec::new();

            for item in &cluster.items {
                keys.push(item.key.clone());
                if let Some(entry) = self.library.get(&item.key) {
                    let locator = {
                        let loc = item.locator.trim();
                        if loc.is_empty() {
                            None
                        } else {
                            Some(SpecificLocator(Locator::Page, LocatorPayload::Str(loc)))
                        }
                    };
                    let purpose = match item.mode {
                        CitationMode::Normal => None,
                        CitationMode::AuthorOnly => Some(CitePurpose::Author),
                        CitationMode::SuppressAuthor => Some(CitePurpose::Year),
                    };
                    items.push(CitationItem::new(entry, locator, None, false, purpose));
                } else {
                    unknown_keys.push(item.key.clone());
                    unknown_out.push((cluster.chapter_index, item.key.clone()));
                }
            }

            if items.is_empty() {
                slots.push((
                    (cluster.chapter_index, cluster.cluster_index),
                    ClusterSlot::AllUnknown { keys, unknown_keys },
                ));
            } else {
                let prefix = cluster
                    .items
                    .first()
                    .map(|i| i.prefix.clone())
                    .unwrap_or_default();
                let suffix = cluster
                    .items
                    .last()
                    .map(|i| i.suffix.clone())
                    .unwrap_or_default();
                let suppress_author_single = cluster.items.len() == 1
                    && cluster.items[0].mode == CitationMode::SuppressAuthor;
                driver.citation(CitationRequest::from_items(
                    items,
                    &self.style,
                    &self.locales,
                ));
                slots.push((
                    (cluster.chapter_index, cluster.cluster_index),
                    ClusterSlot::Driven {
                        keys,
                        unknown_keys,
                        prefix,
                        suffix,
                        suppress_author_single,
                    },
                ));
            }
        }

        let rendered = driver.finish(BibliographyRequest {
            style: &self.style,
            locale: None,
            locale_files: &self.locales,
        });

        let mut cite_iter = rendered.citations.into_iter();
        let mut cluster_map = HashMap::with_capacity(slots.len());

        for (coord, slot) in slots {
            let rendered_cite = match slot {
                ClusterSlot::AllUnknown { keys, unknown_keys } => {
                    let joined = keys.join("; ");
                    let plain = format!("[{joined}]");
                    let html = format!("[{}]", xml_text(&joined));
                    RenderedCite {
                        html,
                        plain,
                        keys,
                        unknown_keys,
                    }
                }
                ClusterSlot::Driven {
                    keys,
                    unknown_keys,
                    prefix,
                    suffix,
                    suppress_author_single,
                } => {
                    let cite = cite_iter
                        .next()
                        .expect("driver produced fewer citations than requests");
                    let mut html = render_elems_html(&cite.citation);
                    let mut plain = render_elems_plain(&cite.citation);

                    // `CitePurpose::Year` emits the bare year (e.g. `1984`) without brackets;
                    // wrap in parentheses if the style uses author-date (round brackets) and none
                    // are present, or keep as-is when prefix/suffix are provided.
                    if suppress_author_single && !plain.starts_with('(') && !plain.starts_with('[')
                    {
                        plain = format!("({plain})");
                        html = format!("({html})");
                    }

                    if !prefix.trim().is_empty() {
                        let p = prefix.trim();
                        plain = format!("{p} {plain}");
                        html = format!("{} {html}", xml_text(p));
                    }
                    if !suffix.trim().is_empty() {
                        let s = suffix.trim();
                        plain = format!("{plain}, {s}");
                        html = format!("{html}, {}", xml_text(s));
                    }
                    if !unknown_keys.is_empty() {
                        let unk = unknown_keys.join("; ");
                        plain.push_str(&format!(" [{unk}]"));
                        html.push_str(&format!(" [{}]", xml_text(&unk)));
                    }

                    RenderedCite {
                        html,
                        plain,
                        keys,
                        unknown_keys,
                    }
                }
            };
            cluster_map.insert(coord, rendered_cite);
        }

        let bib_entries = rendered
            .bibliography
            .map(|b| {
                b.items
                    .into_iter()
                    .map(|item| {
                        let mut html = String::new();
                        let mut plain = String::new();
                        if let Some(ref ff) = item.first_field {
                            let _ = ff.write_buf(&mut html, BufWriteFormat::Html);
                            let _ = ff.write_buf(&mut plain, BufWriteFormat::Plain);
                            if !html.is_empty() && !html.ends_with(' ') {
                                html.push(' ');
                            }
                            if !plain.is_empty() && !plain.ends_with(' ') {
                                plain.push(' ');
                            }
                        }
                        html.push_str(&render_elems_html(&item.content));
                        plain.push_str(&render_elems_plain(&item.content));
                        RenderedBibEntry {
                            key: item.key,
                            html,
                            plain,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        (cluster_map, bib_entries)
    }
}

fn render_elems_html(elems: &ElemChildren) -> String {
    let mut s = String::new();
    let _ = elems.write_buf(&mut s, BufWriteFormat::Html);
    s
}

fn render_elems_plain(elems: &ElemChildren) -> String {
    let mut s = String::new();
    let _ = elems.write_buf(&mut s, BufWriteFormat::Plain);
    s
}

/// One citation item inside a [`CitationClusterSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationItemSpec {
    pub key: String,
    pub prefix: String,
    pub suffix: String,
    pub locator: String,
    pub mode: CitationMode,
}

/// A citation cluster (one or more keys) at a deterministic `(chapter_index, cluster_index)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationClusterSpec {
    pub chapter_index: usize,
    pub cluster_index: usize,
    pub items: Vec<CitationItemSpec>,
}

/// Formatted in-text citation ready for writer emission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedCite {
    pub html: String,
    pub plain: String,
    pub keys: Vec<String>,
    pub unknown_keys: Vec<String>,
}

/// One formatted, CSL-sorted bibliography entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedBibEntry {
    pub key: String,
    pub html: String,
    pub plain: String,
}

/// Pre-computed, immutable citation & bibliography resolution map for a book.
#[derive(Debug, Clone, Default)]
pub struct ResolvedBibliography {
    pub placement: BibPlacement,
    clusters: HashMap<(usize, usize), RenderedCite>,
    book_entries: Vec<RenderedBibEntry>,
    chapter_entries: HashMap<usize, Vec<RenderedBibEntry>>,
    unknown_keys: Vec<(usize, String)>,
}

impl ResolvedBibliography {
    /// Look up a resolved citation cluster by `(chapter_index, cluster_index)`.
    pub fn get_cluster(&self, chapter_index: usize, cluster_index: usize) -> Option<&RenderedCite> {
        self.clusters.get(&(chapter_index, cluster_index))
    }

    /// Book-wide sorted bibliography entries (populated when `placement == BibPlacement::Book`).
    pub fn book_bibliography(&self) -> &[RenderedBibEntry] {
        &self.book_entries
    }

    /// Per-chapter sorted bibliography entries (populated when `placement == BibPlacement::Chapter`).
    pub fn chapter_bibliography(&self, chapter_index: usize) -> &[RenderedBibEntry] {
        self.chapter_entries
            .get(&chapter_index)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// All unknown citation keys encountered during resolution as `(chapter_index, key)`.
    pub fn unknown_keys(&self) -> &[(usize, String)] {
        &self.unknown_keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_BIB: &str = r#"
@book{knuth1984,
  author = {Donald E. Knuth},
  title = {The TeXbook},
  year = {1984},
  publisher = {Addison-Wesley}
}

@article{lamport1994,
  author = {Leslie Lamport},
  title = {LaTeX: A Document Preparation System},
  journal = {Software Practice},
  year = {1994}
}
"#;

    #[test]
    fn loads_biblatex_entries_and_looks_up_keys() {
        let resolver = BibResolver::from_biblatex_str(SAMPLE_BIB, None).unwrap();
        assert_eq!(resolver.len(), 2);
        assert!(resolver.get("knuth1984").is_some());
        assert!(resolver.get("lamport1994").is_some());
        assert!(resolver.get("missing").is_none());
    }

    #[test]
    fn resolves_builtin_csl_styles() {
        assert!(resolve_style(None, None).is_ok());
        assert!(resolve_style(None, Some("apa")).is_ok());
        assert!(resolve_style(None, Some("ieee")).is_ok());
        assert!(resolve_style(None, Some("nonexistent-style-xyz")).is_err());
    }

    #[test]
    fn parses_placement_values() {
        assert_eq!(BibPlacement::parse(None).unwrap(), BibPlacement::Book);
        assert_eq!(
            BibPlacement::parse(Some("book")).unwrap(),
            BibPlacement::Book
        );
        assert_eq!(
            BibPlacement::parse(Some("chapter")).unwrap(),
            BibPlacement::Chapter
        );
        assert!(BibPlacement::parse(Some("section")).is_err());
    }

    fn cite_cluster(
        chapter_index: usize,
        cluster_index: usize,
        items: Vec<(&str, CitationMode)>,
    ) -> CitationClusterSpec {
        CitationClusterSpec {
            chapter_index,
            cluster_index,
            items: items
                .into_iter()
                .map(|(k, mode)| CitationItemSpec {
                    key: k.to_string(),
                    prefix: String::new(),
                    suffix: String::new(),
                    locator: String::new(),
                    mode,
                })
                .collect(),
        }
    }

    #[test]
    fn resolves_author_date_suppress_author_and_unknown_keys() {
        let resolver = BibResolver::from_biblatex_str(SAMPLE_BIB, None).unwrap();
        let clusters = vec![
            cite_cluster(0, 0, vec![("knuth1984", CitationMode::Normal)]),
            cite_cluster(0, 1, vec![("knuth1984", CitationMode::SuppressAuthor)]),
            cite_cluster(0, 2, vec![("lamport1994", CitationMode::AuthorOnly)]),
            cite_cluster(1, 0, vec![("does_not_exist", CitationMode::Normal)]),
        ];

        let resolved = resolver.resolve(&clusters, BibPlacement::Book);
        let c0 = resolved.get_cluster(0, 0).unwrap();
        assert!(
            c0.plain.contains("Knuth") && c0.plain.contains("1984"),
            "got: {}",
            c0.plain
        );

        let c1 = resolved.get_cluster(0, 1).unwrap();
        assert!(
            c1.plain.contains("1984") && !c1.plain.contains("Knuth"),
            "got: {}",
            c1.plain
        );

        let c2 = resolved.get_cluster(0, 2).unwrap();
        assert!(
            c2.plain.contains("Lamport") && !c2.plain.contains("1994"),
            "got: {}",
            c2.plain
        );

        let c3 = resolved.get_cluster(1, 0).unwrap();
        assert_eq!(c3.plain, "[does_not_exist]");
        assert_eq!(
            resolved.unknown_keys(),
            &[(1, "does_not_exist".to_string())]
        );

        let bib = resolved.book_bibliography();
        assert_eq!(bib.len(), 2);
        // Chicago author-date sorts alphabetically by author: Knuth before Lamport.
        assert_eq!(bib[0].key, "knuth1984");
        assert_eq!(bib[1].key, "lamport1994");
    }

    #[test]
    fn disambiguates_same_author_same_year_entries() {
        let bib = r#"
@book{smith2024a,
  author = {Alice Smith},
  title = {First Book},
  year = {2024}
}

@book{smith2024b,
  author = {Alice Smith},
  title = {Second Book},
  year = {2024}
}
"#;
        let resolver = BibResolver::from_biblatex_str(bib, Some("apa")).unwrap();
        let clusters = vec![
            cite_cluster(0, 0, vec![("smith2024b", CitationMode::Normal)]),
            cite_cluster(0, 1, vec![("smith2024a", CitationMode::Normal)]),
        ];
        let resolved = resolver.resolve(&clusters, BibPlacement::Book);
        let c0 = resolved.get_cluster(0, 0).unwrap();
        let c1 = resolved.get_cluster(0, 1).unwrap();
        assert!(
            c0.plain.contains("2024b") || c0.plain.contains("2024a"),
            "expected year suffix disambiguation, got: {}",
            c0.plain
        );
        assert_ne!(c0.plain, c1.plain);
    }

    #[test]
    fn per_chapter_placement_splits_bibliography_entries() {
        let resolver = BibResolver::from_biblatex_str(SAMPLE_BIB, None).unwrap();
        let clusters = vec![
            cite_cluster(0, 0, vec![("knuth1984", CitationMode::Normal)]),
            cite_cluster(1, 0, vec![("lamport1994", CitationMode::Normal)]),
        ];
        let resolved = resolver.resolve(&clusters, BibPlacement::Chapter);
        assert!(resolved.book_bibliography().is_empty());
        assert_eq!(resolved.chapter_bibliography(0).len(), 1);
        assert_eq!(resolved.chapter_bibliography(0)[0].key, "knuth1984");
        assert_eq!(resolved.chapter_bibliography(1).len(), 1);
        assert_eq!(resolved.chapter_bibliography(1)[0].key, "lamport1994");
    }

    #[test]
    fn rejects_oversized_yaml_bibliography() {
        let oversized = "a".repeat(MAX_YAML_BIB_BYTES + 1);
        let err = BibResolver::from_yaml_str(&oversized, None).unwrap_err();
        assert!(
            matches!(err, BibError::YamlTooLarge { size, max } if size == MAX_YAML_BIB_BYTES + 1 && max == MAX_YAML_BIB_BYTES),
            "expected YamlTooLarge, got: {err}"
        );
    }
}
