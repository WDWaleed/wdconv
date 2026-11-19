use serde::Deserialize;
use std::path::{Path, PathBuf};
use wdconv_core::{Error, Result};

/// `wdconv.toml`. Unknown keys are errors, so typos are never silently ignored (S-25).
/// Precedence: CLI flag > `wdconv.toml` > built-in default.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    pub book: BookConfig,
    pub build: BuildConfig,
    pub input: InputConfig,
    pub output: OutputConfig,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BuildConfig {
    /// Number of worker threads for parallel parse.
    pub jobs: Option<usize>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BookConfig {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub identifier: Option<String>,
    /// `"ltr"` or `"rtl"`.
    pub direction: Option<String>,
    /// Path to cover image file.
    pub cover: Option<PathBuf>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InputConfig {
    /// `"strip"` (default), `"escape"` or `"allow"`.
    pub raw: Option<String>,
    pub max_depth: Option<usize>,
    pub max_files: Option<usize>,
    pub max_file_mib: Option<u64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OutputConfig {
    /// Extra stylesheet, relative to the config file.
    pub css: Option<PathBuf>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        toml::from_str(&text).map_err(|e| Error::Config(format!("{}: {e}", path.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_rejects_unknown_keys() {
        let c: Config =
            toml::from_str("[book]\ntitle=\"T\"\nauthors=[\"A\"]\n[input]\nraw=\"escape\"\n")
                .unwrap();
        assert_eq!(c.book.title.as_deref(), Some("T"));
        assert_eq!(c.input.raw.as_deref(), Some("escape"));
        assert!(toml::from_str::<Config>("[book]\ntitel=\"x\"\n").is_err());
        assert!(toml::from_str::<Config>("[bogus]\n").is_err());
        assert!(toml::from_str::<Config>("").is_ok());
    }
}
