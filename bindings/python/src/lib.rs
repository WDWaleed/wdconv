#![forbid(unsafe_code)]

use ::wdconv::v2::{
    ConvertOptions, InMemoryOptions, MemoryChapter, convert as rust_convert,
    convert_in_memory as rust_convert_in_memory,
};
use pyo3::exceptions::{PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::path::PathBuf;
use wdconv_core::Severity;

pyo3::create_exception!(wdconv, WdconvError, PyRuntimeError);

/// Summary returned by [`convert`].
#[pyclass(frozen, get_all)]
#[derive(Debug, Clone)]
pub struct ConvertSummary {
    pub chapters: usize,
    pub assets: usize,
    pub bytes: u64,
    pub warnings: usize,
}

#[pymethods]
impl ConvertSummary {
    fn __repr__(&self) -> String {
        format!(
            "ConvertSummary(chapters={}, assets={}, bytes={}, warnings={})",
            self.chapters, self.assets, self.bytes, self.warnings
        )
    }
}

fn input_ext_for_format(input_format: &str) -> &'static str {
    match input_format.trim().to_ascii_lowercase().as_str() {
        "markdown" | "md" => "md",
        "html" | "htm" => "html",
        "typst" | "typ" => "typ",
        "asciidoc" | "adoc" => "adoc",
        "ipynb" => "ipynb",
        "docx" => "docx",
        "epub" => "epub",
        "pandoc" | "json" => "json",
        _ => "txt",
    }
}

/// Convert an input file or directory on disk to `output_path`.
#[pyfunction]
#[pyo3(signature = (
    input_path,
    output_path,
    *,
    title = None,
    authors = None,
    format = None,
    language = None,
    raw = None,
    toc = true,
    jobs = None
))]
#[allow(clippy::too_many_arguments)]
fn convert(
    py: Python<'_>,
    input_path: PathBuf,
    output_path: PathBuf,
    title: Option<String>,
    authors: Option<Vec<String>>,
    format: Option<String>,
    language: Option<String>,
    raw: Option<String>,
    toc: bool,
    jobs: Option<usize>,
) -> PyResult<ConvertSummary> {
    let opts = ConvertOptions {
        input: input_path,
        output: output_path,
        format,
        title,
        authors: authors.unwrap_or_default(),
        language,
        raw,
        toc,
        jobs,
        ..Default::default()
    };

    let summary = py
        .allow_threads(|| rust_convert(&opts))
        .map_err(|e| WdconvError::new_err(e.to_string()))?;

    let warnings = summary
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();

    Ok(ConvertSummary {
        chapters: summary.chapters,
        assets: summary.assets,
        bytes: summary.bytes,
        warnings,
    })
}

/// Convert in-memory `bytes` or `str` input from `input_format` to `output_format`.
#[pyfunction]
#[pyo3(signature = (
    data,
    input_format,
    output_format,
    *,
    title = None,
    authors = None,
    language = None,
    raw = None,
    toc = true,
    jobs = None
))]
#[allow(clippy::too_many_arguments)]
fn convert_bytes<'py>(
    py: Python<'py>,
    data: &Bound<'py, PyAny>,
    input_format: String,
    output_format: String,
    title: Option<String>,
    authors: Option<Vec<String>>,
    language: Option<String>,
    raw: Option<String>,
    toc: bool,
    jobs: Option<usize>,
) -> PyResult<Bound<'py, PyBytes>> {
    let content: Vec<u8> = if let Ok(b) = data.extract::<Vec<u8>>() {
        b
    } else if let Ok(s) = data.extract::<String>() {
        s.into_bytes()
    } else {
        return Err(PyTypeError::new_err("data must be bytes or str"));
    };

    let ext = input_ext_for_format(&input_format);
    let chapter = MemoryChapter {
        path: PathBuf::from(format!("input.{ext}")),
        content,
    };
    let opts = InMemoryOptions {
        output_format,
        input_format: Some(input_format),
        title,
        authors: authors.unwrap_or_default(),
        language,
        raw,
        toc,
        jobs,
        ..Default::default()
    };

    let out = py
        .allow_threads(|| rust_convert_in_memory(&[chapter], &[], &opts))
        .map_err(|e| WdconvError::new_err(e.to_string()))?;

    Ok(PyBytes::new(py, &out.bytes))
}

#[pymodule]
fn wdconv(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("WdconvError", m.py().get_type::<WdconvError>())?;
    m.add_class::<ConvertSummary>()?;
    m.add_function(wrap_pyfunction!(convert, m)?)?;
    m.add_function(wrap_pyfunction!(convert_bytes, m)?)?;
    Ok(())
}
