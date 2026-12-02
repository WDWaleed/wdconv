#![forbid(unsafe_code)]

use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::path::PathBuf;
use wdconv::v2::{
    ConvertOptions as RustConvertOptions, InMemoryOptions, MemoryChapter, convert as rust_convert,
    convert_in_memory as rust_convert_in_memory,
};
use wdconv_core::Severity;

#[napi(object)]
#[derive(Debug, Clone, Default)]
pub struct ConvertOptions {
    pub title: Option<String>,
    pub authors: Option<Vec<String>>,
    pub format: Option<String>,
    pub language: Option<String>,
    pub raw: Option<String>,
    pub toc: Option<bool>,
    pub jobs: Option<u32>,
}

#[napi(object)]
#[derive(Debug, Clone)]
pub struct ConvertSummary {
    pub chapters: u32,
    pub assets: u32,
    pub bytes: i64,
    pub warnings: u32,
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

fn run_convert_sync(
    input_path: String,
    output_path: String,
    options: Option<ConvertOptions>,
) -> Result<ConvertSummary> {
    let o = options.unwrap_or_default();
    let opts = RustConvertOptions {
        input: PathBuf::from(input_path),
        output: PathBuf::from(output_path),
        format: o.format,
        title: o.title,
        authors: o.authors.unwrap_or_default(),
        language: o.language,
        raw: o.raw,
        toc: o.toc.unwrap_or(true),
        jobs: o.jobs.map(|j| j as usize),
        ..Default::default()
    };
    let summary = rust_convert(&opts).map_err(|e| Error::from_reason(e.to_string()))?;
    let warnings = summary
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    Ok(ConvertSummary {
        chapters: summary.chapters as u32,
        assets: summary.assets as u32,
        bytes: summary.bytes as i64,
        warnings: warnings as u32,
    })
}

fn run_convert_bytes_sync(
    content: Vec<u8>,
    input_format: String,
    output_format: String,
    options: Option<ConvertOptions>,
) -> Result<Vec<u8>> {
    let o = options.unwrap_or_default();
    let ext = input_ext_for_format(&input_format);
    let chapter = MemoryChapter {
        path: PathBuf::from(format!("input.{ext}")),
        content,
    };
    let mem_opts = InMemoryOptions {
        output_format,
        input_format: Some(input_format),
        title: o.title,
        authors: o.authors.unwrap_or_default(),
        language: o.language,
        raw: o.raw,
        toc: o.toc.unwrap_or(true),
        jobs: o.jobs.map(|j| j as usize),
        ..Default::default()
    };
    let out = rust_convert_in_memory(&[chapter], &[], &mem_opts)
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(out.bytes)
}

pub struct ConvertTask {
    input_path: String,
    output_path: String,
    options: Option<ConvertOptions>,
}

#[napi]
impl Task for ConvertTask {
    type Output = ConvertSummary;
    type JsValue = ConvertSummary;

    fn compute(&mut self) -> Result<Self::Output> {
        run_convert_sync(
            self.input_path.clone(),
            self.output_path.clone(),
            self.options.clone(),
        )
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct ConvertBytesTask {
    content: Vec<u8>,
    input_format: String,
    output_format: String,
    options: Option<ConvertOptions>,
}

#[napi]
impl Task for ConvertBytesTask {
    type Output = Vec<u8>;
    type JsValue = Buffer;

    fn compute(&mut self) -> Result<Self::Output> {
        run_convert_bytes_sync(
            std::mem::take(&mut self.content),
            self.input_format.clone(),
            self.output_format.clone(),
            self.options.clone(),
        )
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output.into())
    }
}

/// Synchronously convert an input file or directory on disk to `outputPath`.
#[napi]
pub fn convert_sync(
    input_path: String,
    output_path: String,
    options: Option<ConvertOptions>,
) -> Result<ConvertSummary> {
    run_convert_sync(input_path, output_path, options)
}

/// Asynchronously convert an input file or directory on disk to `outputPath`.
#[napi]
pub fn convert(
    input_path: String,
    output_path: String,
    options: Option<ConvertOptions>,
) -> AsyncTask<ConvertTask> {
    AsyncTask::new(ConvertTask {
        input_path,
        output_path,
        options,
    })
}

fn extract_input_bytes(input: Either<Buffer, String>) -> Vec<u8> {
    match input {
        Either::A(buf) => buf.to_vec(),
        Either::B(s) => s.into_bytes(),
    }
}

/// Synchronously convert an in-memory `Buffer | string` from `inputFormat` to `outputFormat`.
#[napi]
pub fn convert_bytes_sync(
    input: Either<Buffer, String>,
    input_format: String,
    output_format: String,
    options: Option<ConvertOptions>,
) -> Result<Buffer> {
    let bytes = run_convert_bytes_sync(
        extract_input_bytes(input),
        input_format,
        output_format,
        options,
    )?;
    Ok(bytes.into())
}

/// Asynchronously convert an in-memory `Buffer | string` from `inputFormat` to `outputFormat`.
#[napi]
pub fn convert_bytes(
    input: Either<Buffer, String>,
    input_format: String,
    output_format: String,
    options: Option<ConvertOptions>,
) -> AsyncTask<ConvertBytesTask> {
    AsyncTask::new(ConvertBytesTask {
        content: extract_input_bytes(input),
        input_format,
        output_format,
        options,
    })
}
