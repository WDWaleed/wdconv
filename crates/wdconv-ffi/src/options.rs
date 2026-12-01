#![forbid(unsafe_code)]

use std::path::PathBuf;
use wdconv::v2::{ConvertOptions, InMemoryOptions, MemoryChapter, convert, convert_in_memory};
use wdconv_core::Severity;

/// Opaque configuration options for `wdconv` FFI calls.
#[derive(Debug, Clone, Default)]
pub struct WdconvOptions {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub format: Option<String>,
    pub language: Option<String>,
    pub raw_policy: Option<String>,
    pub strict_warnings: bool,
}

impl WdconvOptions {
    pub(crate) fn run_convert_dir(
        &self,
        input_dir: &str,
        output_path: &str,
    ) -> Result<i32, String> {
        let opts = ConvertOptions {
            input: PathBuf::from(input_dir),
            output: PathBuf::from(output_path),
            format: self.format.clone(),
            title: self.title.clone(),
            authors: self.authors.clone(),
            language: self.language.clone(),
            raw: self.raw_policy.clone(),
            toc: true,
            ..Default::default()
        };
        let summary = convert(&opts).map_err(|e| e.to_string())?;
        let has_warnings = summary
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Warning);
        if self.strict_warnings && has_warnings {
            Ok(2)
        } else {
            Ok(0)
        }
    }

    pub(crate) fn run_convert_bytes(
        &self,
        bytes: &[u8],
        input_format: &str,
        output_format: &str,
    ) -> Result<(Vec<u8>, i32), String> {
        let ext = match input_format.trim().to_ascii_lowercase().as_str() {
            "markdown" | "md" => "md",
            "html" | "htm" => "html",
            "typst" | "typ" => "typ",
            "asciidoc" | "adoc" => "adoc",
            "ipynb" => "ipynb",
            "docx" => "docx",
            "epub" => "epub",
            "pandoc" | "json" => "json",
            _ => "txt",
        };
        let chapter = MemoryChapter {
            path: PathBuf::from(format!("input.{ext}")),
            content: bytes.to_vec(),
        };
        let mem_opts = InMemoryOptions {
            output_format: output_format.to_string(),
            input_format: Some(input_format.to_string()),
            title: self.title.clone(),
            authors: self.authors.clone(),
            language: self.language.clone(),
            raw: self.raw_policy.clone(),
            toc: true,
            ..Default::default()
        };
        let out = convert_in_memory(&[chapter], &[], &mem_opts).map_err(|e| e.to_string())?;
        let has_warnings = out
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Warning);
        let code = if self.strict_warnings && has_warnings {
            2
        } else {
            0
        };
        Ok((out.bytes, code))
    }
}
