//! CSL bibliography loading and citation resolution engine (M21).

use std::path::Path;
use std::sync::{Arc, LazyLock};

use citationberg::{IndependentStyle, Locale, Style};
use hayagriva::archive::{self, ArchivedStyle};
use hayagriva::io::{from_biblatex_str, from_yaml_str};
use hayagriva::{Entry, Library};
use thiserror::Error;

/// Shared decoded CSL locales (parsed from embedded CBOR once per process).
static DEFAULT_LOCALES: LazyLock<Arc<Vec<Locale>>> =
    LazyLock::new(|| Arc::new(archive::locales()));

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
        let library = from_yaml_str(yaml_src).map_err(|e| BibError::YamlParse(e.to_string()))?;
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
        let raw = std::fs::read_to_string(bib_path).map_err(|source| BibError::Io {
            path: bib_path.display().to_string(),
            source,
        })?;
        let ext = bib_path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let library = match ext.as_deref() {
            Some("yml" | "yaml") => {
                from_yaml_str(&raw).map_err(|e| BibError::YamlParse(e.to_string()))?
            }
            _ => from_biblatex_str(&raw).map_err(|errs| {
                let msg = errs
                    .into_iter()
                    .map(|e| e.to_string())
                    .collect::<Vec<_>>()
                    .join("; ");
                BibError::BibParse(msg)
            })?,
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
}
