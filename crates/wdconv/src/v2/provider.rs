use bumpalo::Bump;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use wdconv_assets::AssetStore;
use wdconv_core::text::humanize;
use wdconv_core::{ChapterEntry, Error, Limits, RawPolicy, Report, Result};
use wdconv_ir::ReadOutput;
use wdconv_pandoc::PandocReader;
use wdconv_readers::epub::read_epub_chapter_from_bytes;
use wdconv_readers::{
    AsciiDocOptions, DocxTrackedChanges, IpynbOptions, MarkdownReader, ReadCtx, ReaderRegistry,
    read_asciidoc_with_options, read_docx_with_options, read_ipynb_with_options,
};
use wdconv_writers::ChapterProvider;

/// An in-memory source chapter for [`convert_in_memory`](super::convert_in_memory).
#[derive(Debug, Clone)]
pub struct MemoryChapter {
    pub path: PathBuf,
    pub content: Vec<u8>,
}

/// An in-memory asset (image, etc.) for [`convert_in_memory`](super::convert_in_memory).
#[derive(Debug, Clone)]
pub struct MemoryAsset {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// Reads chapters from an in-memory map without touching the filesystem.
pub struct MemoryProvider<'p> {
    pub chapters: HashMap<PathBuf, &'p [u8]>,
    pub root: &'p Path,
    pub assets: &'p AssetStore,
    pub report: &'p Report,
    pub limits: &'p Limits,
    pub raw: RawPolicy,
    pub docx_tracked_changes: DocxTrackedChanges,
    pub ipynb: IpynbOptions,
    pub input_format: Option<&'p str>,
}

impl ChapterProvider for MemoryProvider<'_> {
    fn with_chapter(
        &self,
        entry: &ChapterEntry,
        f: &mut dyn for<'x> FnMut(ReadOutput<'x>) -> Result<()>,
    ) -> Result<()> {
        let raw_bytes = self.chapters.get(&entry.source).copied().ok_or_else(|| {
            Error::Config(format!(
                "missing in-memory chapter: {}",
                entry.source.display()
            ))
        })?;
        if raw_bytes.len() as u64 > self.limits.max_file_bytes {
            return Err(Error::Limit(format!(
                "{} is {} bytes (limit {})",
                entry.source.display(),
                raw_bytes.len(),
                self.limits.max_file_bytes
            )));
        }
        let source = entry.source.display().to_string();
        let base_dir = entry.source.parent().unwrap_or(self.root);
        let ctx = ReadCtx {
            assets: self.assets,
            report: self.report,
            root: self.root,
            base_dir,
            limits: self.limits,
            raw: self.raw,
            source: &source,
        };
        let arena = Bump::new();
        let ext_lower = entry
            .source
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let explicit_lower = self.input_format.map(str::to_ascii_lowercase);
        let is_docx = explicit_lower.as_deref() == Some("docx")
            || (explicit_lower.is_none() && ext_lower.as_deref() == Some("docx"));
        let is_epub = explicit_lower.as_deref() == Some("epub")
            || (explicit_lower.is_none() && ext_lower.as_deref() == Some("epub"));
        if is_docx {
            let mut out =
                read_docx_with_options(&arena, raw_bytes, &ctx, self.docx_tracked_changes)?;
            if out
                .meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .is_none()
            {
                out.meta.title = Some(humanize(&entry.stem));
            }
            return f(out);
        }
        if is_epub {
            let mut out = read_epub_chapter_from_bytes(&arena, raw_bytes, entry.index, &ctx)?;
            if out
                .meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .is_none()
            {
                out.meta.title = Some(humanize(&entry.stem));
            }
            return f(out);
        }

        let sample = &raw_bytes[..raw_bytes.len().min(512)];
        let full_text = decode(raw_bytes.to_vec(), &source, self.report);
        let mut registry = ReaderRegistry::with_defaults();
        registry.register(Box::new(PandocReader));
        let reader = registry
            .resolve(self.input_format, &entry.source, sample)
            .unwrap_or(&MarkdownReader);
        let asciidoc_opts = AsciiDocOptions {
            allow_includes: false,
            max_include_depth: 0,
        };
        let mut out = if reader.id() == "asciidoc" {
            read_asciidoc_with_options(&arena, &full_text, &ctx, asciidoc_opts)
        } else if reader.id() == "ipynb" {
            read_ipynb_with_options(&arena, &full_text, &ctx, self.ipynb)
        } else {
            reader.read(&arena, &full_text, &ctx)
        };
        if out
            .meta
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .is_none()
        {
            out.meta.title = Some(humanize(&entry.stem));
        }
        f(out)
    }
}

/// Reads chapters lazily from disk. One chapter's source text and arena live at a time.
pub struct FsProvider<'p> {
    pub root: &'p Path,
    pub assets: &'p AssetStore,
    pub report: &'p Report,
    pub limits: &'p Limits,
    pub raw: RawPolicy,
    pub docx_tracked_changes: DocxTrackedChanges,
    pub asciidoc: AsciiDocOptions,
    pub ipynb: IpynbOptions,
    pub input_format: Option<&'p str>,
}

fn decode(bytes: Vec<u8>, source: &str, report: &Report) -> String {
    let bytes = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => rest.to_vec(),
        None => bytes,
    };
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => {
            let bytes = e.into_bytes();
            let mut det = chardetng::EncodingDetector::new();
            det.feed(&bytes, true);
            let enc = det.guess(None, true);
            report.warn(
                "encoding-detected",
                source,
                format!("not valid UTF-8; decoded as {}", enc.name()),
            );
            enc.decode_without_bom_handling(&bytes).0.into_owned()
        }
    }
}

impl ChapterProvider for FsProvider<'_> {
    fn with_chapter(
        &self,
        entry: &ChapterEntry,
        f: &mut dyn for<'x> FnMut(ReadOutput<'x>) -> Result<()>,
    ) -> Result<()> {
        let source = entry.source.display().to_string();
        let file = File::open(&entry.source).map_err(|e| Error::io(&entry.source, e))?;
        let len = file
            .metadata()
            .map_err(|e| Error::io(&entry.source, e))?
            .len();
        if len > self.limits.max_file_bytes {
            return Err(Error::Limit(format!(
                "{source} is {len} bytes (limit {})",
                self.limits.max_file_bytes
            )));
        }
        // read at most limit+1 bytes: the file could grow between stat and read
        let mut bytes = Vec::with_capacity(len as usize);
        file.take(self.limits.max_file_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Error::io(&entry.source, e))?;
        if bytes.len() as u64 > self.limits.max_file_bytes {
            return Err(Error::Limit(format!(
                "{source} exceeds {} bytes",
                self.limits.max_file_bytes
            )));
        }

        let base_dir = entry.source.parent().unwrap_or(self.root);
        let ctx = ReadCtx {
            assets: self.assets,
            report: self.report,
            root: self.root,
            base_dir,
            limits: self.limits,
            raw: self.raw,
            source: &source,
        };
        let arena = Bump::new();

        // Binary `.docx` and `.epub` packages must bypass text `decode()` / `chardetng`.
        let ext_lower = entry
            .source
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let explicit_lower = self.input_format.map(str::to_ascii_lowercase);
        let is_docx = explicit_lower.as_deref() == Some("docx")
            || (explicit_lower.is_none() && ext_lower.as_deref() == Some("docx"));
        let is_epub = explicit_lower.as_deref() == Some("epub")
            || (explicit_lower.is_none() && ext_lower.as_deref() == Some("epub"));
        if is_docx {
            let mut out = read_docx_with_options(&arena, &bytes, &ctx, self.docx_tracked_changes)?;
            if out
                .meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .is_none()
            {
                out.meta.title = Some(humanize(&entry.stem));
            }
            return f(out);
        }
        if is_epub {
            let mut out = read_epub_chapter_from_bytes(&arena, &bytes, entry.index, &ctx)?;
            if out
                .meta
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .is_none()
            {
                out.meta.title = Some(humanize(&entry.stem));
            }
            return f(out);
        }

        let sample = bytes[..bytes.len().min(512)].to_vec();
        let full_text = decode(bytes, &source, self.report);

        // For split single-file mode: slice only the relevant byte range.
        let text_slice: &str = if let Some((start, end)) = entry.byte_range {
            let end = end.min(full_text.len());
            full_text.get(start..end).ok_or_else(|| {
                Error::Config(format!(
                    "{source}: byte_range ({start}..{end}) is not on a UTF-8 boundary"
                ))
            })?
        } else {
            &full_text
        };

        let mut registry = ReaderRegistry::with_defaults();
        registry.register(Box::new(PandocReader));
        let reader = registry
            .resolve(self.input_format, &entry.source, &sample)
            .unwrap_or(&MarkdownReader);
        let mut out = if reader.id() == "asciidoc" {
            read_asciidoc_with_options(&arena, text_slice, &ctx, self.asciidoc)
        } else if reader.id() == "ipynb" {
            read_ipynb_with_options(&arena, text_slice, &ctx, self.ipynb)
        } else {
            reader.read(&arena, text_slice, &ctx)
        };
        if out
            .meta
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .is_none()
        {
            out.meta.title = Some(humanize(&entry.stem));
        }
        f(out)
    }
}
