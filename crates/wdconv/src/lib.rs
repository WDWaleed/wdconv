//! # wdconv
//!
//! A reusable Rust library for compiling structured documents into cleanly formatted,
//! standard-compliant EPUB 3.3 publications with an automatically generated, properly nested
//! Table of Contents.
//!
//! ## Quickstart
//!
//! ```no_run
//! use wdconv::{convert_dir, ConvertOptions, SectionPages};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let options = ConvertOptions::builder()
//!     .title("My Publication")
//!     .author("Jane Doe")
//!     .language("en")
//!     .section_pages(SectionPages::All)
//!     .build()?;
//!
//! let report = convert_dir("input_folder", "output.epub", &options)?;
//! println!("Compiled {} chapters", report.chapters);
//! # Ok(())
//! # }
//! ```
//!
//! ## Core Architecture
//!
//! The library is organized into three usable layers:
//!
//! 1. **Packager**: Programmatic packaging of an in-memory [`Book`] into a stream via [`write_epub`].
//! 2. **Content pipeline**: Document parsing, sanitization ([`sanitize_html`]), link rewriting, and asset storage ([`AssetStore`]).
//! 3. **Folder adapter**: Directory scanning ([`scan_dir`]), planning ([`plan_dir_with_report`]), and conversion via [`convert_dir`] or [`build_book`].

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod assets;
pub mod convert;
pub mod epub;
pub mod error;
pub mod model;
pub mod options;
pub mod plan;
pub mod report;
pub mod scan;
pub mod util;
pub mod v2;
pub mod xhtml;

pub use assets::AssetStore;
pub use convert::{Context, ConvertedDoc, ConverterRegistry, FormatConverter};
pub use epub::template::{DEFAULT_CSS, render_chapter_document, render_section_page};
pub use epub::validate_book;
pub use error::Error;
pub use model::{
    Asset, AssetRef, Book, Chapter, ChapterId, ChapterKind, CustomMeta, EmbeddedAsset, Metadata,
    SourceFile, SourceNode, TocEntry,
};
pub use options::{
    ConvertOptions, ConvertOptionsBuilder, Direction, SectionPages, validate_bcp47_shape,
};
pub use plan::{Plan, PlanEntry, create_plan};
pub use report::{Report, Warning, WarningKind};
pub use scan::{SourceTree, scan_dir};
pub use util::generate_slug;
pub use xhtml::{
    SanitizeOptions, SanitizeOptionsBuilder, SanitizedDocument, extract_chapter_title,
    sanitize_html,
};

use std::io::{Seek, Write};
use std::path::Path;
use tracing::{debug, info, warn};

/// Compiles an input directory of documents into an EPUB file at the specified output path.
///
/// Writes atomically to a temporary file in the destination directory and renames upon success.
/// Missing parent directories are created automatically.
///
/// # Examples
///
/// ```no_run
/// use wdconv::{convert_dir, ConvertOptions};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let options = ConvertOptions::builder()
///     .title("My Book")
///     .author("Author Name")
///     .build()?;
///
/// let report = convert_dir("source_directory", "output.epub", &options)?;
/// println!("Generated {} chapters", report.chapters);
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`Error`] if directory scanning, document conversion, or EPUB packaging fails.
pub fn convert_dir(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    options: &ConvertOptions,
) -> Result<Report, Error> {
    let output_path = output.as_ref();

    if output_path.exists() && !options.overwrite {
        return Err(Error::Packaging(format!(
            "output file already exists: {} (pass --force to overwrite)",
            output_path.display()
        )));
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(e, parent))?;
        }
    }

    let parent_dir = output_path.parent().unwrap_or_else(|| Path::new("."));
    let mut temp_file = tempfile::Builder::new()
        .prefix(".wdconv-tmp-")
        .tempfile_in(parent_dir)
        .map_err(|e| Error::io(e, parent_dir))?;

    let report = convert_dir_streaming(input, options, &mut temp_file)?;

    if options.overwrite {
        temp_file.persist(output_path).map_err(|e| {
            Error::Packaging(format!("failed to finalize output file: {}", e.error))
        })?;
    } else {
        temp_file
            .persist_noclobber(output_path)
            .map_err(|e| match e.error.kind() {
                std::io::ErrorKind::AlreadyExists => Error::Packaging(format!(
                    "output file already exists: {} (pass --force to overwrite)",
                    output_path.display()
                )),
                _ => Error::Packaging(format!("failed to finalize output file: {}", e.error)),
            })?;
    }

    Ok(report)
}

/// Compiles an input directory of documents into an EPUB archive, streaming chapters directly
/// into a [`Write`] + [`Seek`] destination to maintain a bounded O(largest chapter) memory footprint.
///
/// Unlike [`build_book`] followed by [`write_epub`], this function avoids buffering all chapter
/// documents and binary assets in memory simultaneously.
pub fn convert_dir_streaming<W: Write + Seek>(
    input: impl AsRef<Path>,
    options: &ConvertOptions,
    mut out: W,
) -> Result<Report, Error> {
    let mut report = Report::new();
    info!(
        title = %options.title,
        input = %input.as_ref().display(),
        "starting streaming book build"
    );
    let tree = scan_dir(&input, options, &mut report)?;
    let mut plan = create_plan(&tree, options, &mut report)?;

    let is_rtl = epub::opf::resolve_is_rtl(options.direction, &options.language);
    let registry = options
        .converter_registry
        .as_deref()
        .cloned()
        .unwrap_or_else(convert::ConverterRegistry::with_defaults);
    let path_map_arc = std::sync::Arc::new(plan.path_map);
    let asset_store_arc = std::sync::Arc::new(std::sync::Mutex::new(assets::AssetStore::new()));
    let input_root_buf = input.as_ref().to_path_buf();

    let modified_time = options.modified.unwrap_or_else(std::time::SystemTime::now);
    let zip_time = epub::system_time_to_zip_datetime(modified_time);
    let mut deflated_options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    if let Some(zt) = zip_time {
        deflated_options = deflated_options.last_modified_time(zt);
    }

    let mut writer = zip::write::ZipWriter::new(&mut out);
    epub::write_ocf_container(&mut writer, zip_time)?;

    // Write OEBPS/styles/main.css
    writer
        .start_file("OEBPS/styles/main.css", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write main.css entry: {e}")))?;
    let css_content = match &options.custom_css {
        Some(custom) if !custom.trim().is_empty() => {
            format!(
                "{}\n\n/* Custom Styles */\n{}\n",
                epub::template::DEFAULT_CSS,
                custom.trim()
            )
        }
        _ => epub::template::DEFAULT_CSS.to_string(),
    };
    writer
        .write_all(css_content.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write main.css data: {e}")))?;

    let mut chapter_skeletons = Vec::with_capacity(plan.entries.len());

    for entry in &plan.entries {
        let zip_path = format!("OEBPS/{}", entry.epub_path);
        match entry.kind {
            ChapterKind::SectionPage { depth } => {
                debug!(title = %entry.title, depth, "rendering section page");
                let xhtml = epub::template::render_section_page(
                    &entry.title,
                    depth,
                    &options.language,
                    is_rtl,
                );
                writer
                    .start_file(&zip_path, deflated_options)
                    .map_err(|e| {
                        Error::Packaging(format!("failed to write chapter entry '{zip_path}': {e}"))
                    })?;
                writer.write_all(xhtml.as_bytes()).map_err(|e| {
                    Error::Packaging(format!("failed to write chapter content '{zip_path}': {e}"))
                })?;

                chapter_skeletons.push(Chapter {
                    id: entry.id,
                    kind: entry.kind,
                    title: entry.title.clone(),
                    path: entry.epub_path.clone(),
                    xhtml: String::new(),
                });
            }
            ChapterKind::Content => {
                let source_path = entry.source_path.as_ref().ok_or_else(|| {
                    Error::Conversion(format!("missing source path for entry '{}'", entry.title))
                })?;

                let ext = source_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();

                debug!(path = %source_path.display(), ext = %ext, "converting chapter");
                let converter = registry.get(&ext).ok_or_else(|| {
                    Error::Conversion(format!(
                        "unsupported file format '.{ext}' for path: {}",
                        source_path.display()
                    ))
                })?;

                let rel_path = entry
                    .rel_source_path
                    .clone()
                    .unwrap_or_else(|| source_path.clone());

                let src_file = SourceFile::new(source_path.clone(), rel_path.clone(), ext);
                let mut ctx = convert::Context::new(&mut report);
                let converted_doc = converter.to_html(&src_file, &mut ctx)?;

                let stem = source_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");

                let sanitize_opts = SanitizeOptions::builder()
                    .language(&options.language)
                    .max_dom_depth(options.max_dom_depth)
                    .is_rtl(is_rtl)
                    .path_map(std::sync::Arc::clone(&path_map_arc))
                    .shared_asset_store(std::sync::Arc::clone(&asset_store_arc))
                    .input_root(input_root_buf.clone())
                    .max_image_size(options.max_image_size)
                    .build();

                let sanitized = sanitize_html(
                    &converted_doc.html,
                    stem,
                    Some(&rel_path),
                    &sanitize_opts,
                    &mut report,
                );

                writer
                    .start_file(&zip_path, deflated_options)
                    .map_err(|e| {
                        Error::Packaging(format!("failed to write chapter entry '{zip_path}': {e}"))
                    })?;
                writer.write_all(sanitized.xhtml.as_bytes()).map_err(|e| {
                    Error::Packaging(format!("failed to write chapter content '{zip_path}': {e}"))
                })?;

                chapter_skeletons.push(Chapter {
                    id: entry.id,
                    kind: entry.kind,
                    title: sanitized.title,
                    path: entry.epub_path.clone(),
                    xhtml: String::new(),
                });
            }
        }
    }

    let mut metadata = Metadata::new(
        options.title.clone(),
        options.authors.clone(),
        options.language.clone(),
    );
    metadata.modified = options.modified;
    metadata.direction = Some(options.direction);
    metadata.identifier = options.identifier.clone();
    metadata.identifier_seed = options.identifier_seed.clone();

    // Process cover image if provided explicitly or discovered in input root.
    if let Some(cover_candidate) = resolve_cover_file(&tree.root, options) {
        debug!(path = %cover_candidate.display(), "processing cover image");
        match std::fs::read(&cover_candidate) {
            Ok(bytes) => {
                if bytes.len() as u64 > options.max_image_size {
                    warn!(path = %cover_candidate.display(), bytes = bytes.len(), "cover image exceeds maximum size limit; skipping");
                    report.push_warning(Warning::with_path(
                        &cover_candidate,
                        WarningKind::OversizedAsset,
                        format!(
                            "cover image '{}' ({} bytes) exceeds maximum image size limit ({} bytes)",
                            cover_candidate.display(),
                            bytes.len(),
                            options.max_image_size
                        ),
                    ));
                } else {
                    let ext = cover_candidate
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    if let Some(img_format) = assets::detect_image_format(ext, &bytes) {
                        let mut store = asset_store_arc.lock().unwrap_or_else(|p| p.into_inner());
                        let oebps_path =
                            store.store_image(bytes, img_format.ext, img_format.media_type);
                        info!(oebps_path = %oebps_path, media_type = img_format.media_type, "cover image embedded");
                        metadata.cover = Some(AssetRef(oebps_path));
                    } else {
                        warn!(path = %cover_candidate.display(), "unsupported cover image format; skipping");
                        report.push_warning(Warning::with_path(
                            &cover_candidate,
                            WarningKind::UnsupportedExtension,
                            format!(
                                "unsupported cover image format for file '{}'",
                                cover_candidate.display()
                            ),
                        ));
                    }
                }
            }
            Err(e) => {
                warn!(path = %cover_candidate.display(), error = %e, "failed to read cover image");
                report.push_warning(Warning::with_path(
                    &cover_candidate,
                    WarningKind::MissingAsset,
                    format!(
                        "failed to read cover image at '{}': {e}",
                        cover_candidate.display()
                    ),
                ));
            }
        }
    }

    let mut final_assets = match std::sync::Arc::try_unwrap(asset_store_arc) {
        Ok(mutex) => mutex
            .into_inner()
            .unwrap_or_else(|p| p.into_inner())
            .into_assets(),
        Err(arc) => arc
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .into_assets(),
    };

    // Write all assets to ZIP and drop payloads
    for asset in &mut final_assets {
        let zip_path = format!("OEBPS/{}", asset.path);
        writer
            .start_file(&zip_path, deflated_options)
            .map_err(|e| {
                Error::Packaging(format!("failed to write asset entry '{zip_path}': {e}"))
            })?;
        writer.write_all(&asset.bytes).map_err(|e| {
            Error::Packaging(format!("failed to write asset content '{zip_path}': {e}"))
        })?;
        // Free payload immediately to keep peak memory minimal
        asset.bytes = Vec::new();
    }

    update_toc_titles(&mut plan.toc, &chapter_skeletons);
    // report.chapters and report.sections were already set correctly by create_plan
    // (which distinguishes ChapterKind::Content vs ChapterKind::SectionPage).
    // Only update assets, which are known after the asset store is drained.
    report.assets = final_assets.len();

    let book_skeleton = Book {
        metadata,
        chapters: chapter_skeletons,
        toc: plan.toc,
        assets: final_assets,
        custom_css: options.custom_css.clone(),
    };

    let identifier = epub::opf::resolve_identifier(
        &book_skeleton,
        book_skeleton.metadata.identifier_seed.as_deref(),
    );

    // Write OEBPS/content.opf
    let opf_xml = epub::opf::generate_opf(
        &book_skeleton,
        &identifier,
        modified_time,
        options.direction,
    )?;
    writer
        .start_file("OEBPS/content.opf", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write content.opf entry: {e}")))?;
    writer
        .write_all(opf_xml.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write content.opf data: {e}")))?;

    // Write OEBPS/nav.xhtml
    let nav_xhtml = epub::nav::generate_nav_xhtml(&book_skeleton, is_rtl)?;
    writer
        .start_file("OEBPS/nav.xhtml", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write nav.xhtml entry: {e}")))?;
    writer
        .write_all(nav_xhtml.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write nav.xhtml data: {e}")))?;

    // Write OEBPS/toc.ncx
    let toc_ncx = epub::nav::generate_toc_ncx(&book_skeleton, &identifier)?;
    writer
        .start_file("OEBPS/toc.ncx", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write toc.ncx entry: {e}")))?;
    writer
        .write_all(toc_ncx.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write toc.ncx data: {e}")))?;

    writer
        .finish()
        .map_err(|e| Error::Packaging(format!("failed to finalize EPUB archive: {e}")))?;

    info!(
        chapters = report.chapters,
        assets = report.assets,
        warnings = report.warnings.len(),
        "streaming book build complete"
    );

    Ok(report)
}

/// Builds an in-memory [`Book`] representation from an input folder without packaging.
///
/// Converts all discovered source files, executes the XHTML sanitization pipeline,
/// derives headings, and constructs the hierarchical Table of Contents.
///
/// # Examples
///
/// ```no_run
/// use wdconv::{build_book, ConvertOptions};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let options = ConvertOptions::builder()
///     .title("My Book")
///     .author("Author Name")
///     .build()?;
///
/// let (book, report) = build_book("source_directory", &options)?;
/// println!("Built book with {} chapters", book.chapters.len());
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`Error`] if scanning or document conversion fails.
pub fn build_book(
    input: impl AsRef<Path>,
    options: &ConvertOptions,
) -> Result<(Book, Report), Error> {
    let mut report = Report::new();
    info!(title = %options.title, input = %input.as_ref().display(), "starting book build");
    let tree = scan_dir(&input, options, &mut report)?;
    let plan = create_plan(&tree, options, &mut report)?;

    let is_rtl = epub::opf::resolve_is_rtl(options.direction, &options.language);
    let registry = options
        .converter_registry
        .as_deref()
        .cloned()
        .unwrap_or_else(convert::ConverterRegistry::with_defaults);
    let path_map_arc = std::sync::Arc::new(plan.path_map);
    let asset_store_arc = std::sync::Arc::new(std::sync::Mutex::new(assets::AssetStore::new()));
    let input_root_buf = input.as_ref().to_path_buf();

    let mut chapters = Vec::with_capacity(plan.entries.len());

    for entry in &plan.entries {
        match entry.kind {
            ChapterKind::SectionPage { depth } => {
                debug!(title = %entry.title, depth, "rendering section page");
                let xhtml = epub::template::render_section_page(
                    &entry.title,
                    depth,
                    &options.language,
                    is_rtl,
                );
                chapters.push(Chapter {
                    id: entry.id,
                    kind: entry.kind,
                    title: entry.title.clone(),
                    path: entry.epub_path.clone(),
                    xhtml,
                });
            }
            ChapterKind::Content => {
                let source_path = entry.source_path.as_ref().ok_or_else(|| {
                    Error::Conversion(format!("missing source path for entry '{}'", entry.title))
                })?;

                let ext = source_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();

                debug!(path = %source_path.display(), ext = %ext, "converting chapter");
                let converter = registry.get(&ext).ok_or_else(|| {
                    Error::Conversion(format!(
                        "unsupported file format '.{ext}' for path: {}",
                        source_path.display()
                    ))
                })?;

                let rel_path = entry
                    .rel_source_path
                    .clone()
                    .unwrap_or_else(|| source_path.clone());

                let src_file = SourceFile::new(source_path.clone(), rel_path.clone(), ext);
                let mut ctx = convert::Context::new(&mut report);
                let converted_doc = converter.to_html(&src_file, &mut ctx)?;

                let stem = source_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");

                let sanitize_opts = SanitizeOptions::builder()
                    .language(&options.language)
                    .max_dom_depth(options.max_dom_depth)
                    .is_rtl(is_rtl)
                    .path_map(std::sync::Arc::clone(&path_map_arc))
                    .shared_asset_store(std::sync::Arc::clone(&asset_store_arc))
                    .input_root(input_root_buf.clone())
                    .max_image_size(options.max_image_size)
                    .build();

                let sanitized = sanitize_html(
                    &converted_doc.html,
                    stem,
                    Some(&rel_path),
                    &sanitize_opts,
                    &mut report,
                );

                chapters.push(Chapter {
                    id: entry.id,
                    kind: entry.kind,
                    title: sanitized.title,
                    path: entry.epub_path.clone(),
                    xhtml: sanitized.xhtml,
                });
            }
        }
    }

    let mut toc = plan.toc;
    update_toc_titles(&mut toc, &chapters);

    let mut metadata = Metadata::new(
        options.title.clone(),
        options.authors.clone(),
        options.language.clone(),
    );
    metadata.modified = options.modified;
    metadata.direction = Some(options.direction);
    metadata.identifier = options.identifier.clone();
    metadata.identifier_seed = options.identifier_seed.clone();

    // Process cover image if provided explicitly or discovered in input root.
    if let Some(cover_candidate) = resolve_cover_file(&tree.root, options) {
        debug!(path = %cover_candidate.display(), "processing cover image");
        match std::fs::read(&cover_candidate) {
            Ok(bytes) => {
                if bytes.len() as u64 > options.max_image_size {
                    warn!(path = %cover_candidate.display(), bytes = bytes.len(), "cover image exceeds maximum size limit; skipping");
                    report.push_warning(Warning::with_path(
                        &cover_candidate,
                        WarningKind::OversizedAsset,
                        format!(
                            "cover image '{}' ({} bytes) exceeds maximum image size limit ({} bytes)",
                            cover_candidate.display(),
                            bytes.len(),
                            options.max_image_size
                        ),
                    ));
                } else {
                    let ext = cover_candidate
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    if let Some(img_format) = assets::detect_image_format(ext, &bytes) {
                        let mut store = asset_store_arc.lock().unwrap_or_else(|p| p.into_inner());
                        let oebps_path =
                            store.store_image(bytes, img_format.ext, img_format.media_type);
                        info!(oebps_path = %oebps_path, media_type = img_format.media_type, "cover image embedded");
                        metadata.cover = Some(AssetRef(oebps_path));
                    } else {
                        warn!(path = %cover_candidate.display(), "unsupported cover image format; skipping");
                        report.push_warning(Warning::with_path(
                            &cover_candidate,
                            WarningKind::UnsupportedExtension,
                            format!(
                                "unsupported cover image format for file '{}'",
                                cover_candidate.display()
                            ),
                        ));
                    }
                }
            }
            Err(e) => {
                warn!(path = %cover_candidate.display(), error = %e, "failed to read cover image");
                report.push_warning(Warning::with_path(
                    &cover_candidate,
                    WarningKind::MissingAsset,
                    format!(
                        "failed to read cover image at '{}': {e}",
                        cover_candidate.display()
                    ),
                ));
            }
        }
    }

    // Consume the asset store directly via Arc::try_unwrap, avoiding a full clone of all asset payloads.
    let final_assets = match std::sync::Arc::try_unwrap(asset_store_arc) {
        Ok(mutex) => mutex
            .into_inner()
            .unwrap_or_else(|p| p.into_inner())
            .into_assets(),
        Err(arc) => arc
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .into_assets(),
    };
    report.assets = final_assets.len();

    info!(
        chapters = report.chapters,
        assets = report.assets,
        warnings = report.warnings.len(),
        "book build complete"
    );
    let book = Book {
        metadata,
        chapters,
        toc,
        assets: final_assets,
        custom_css: options.custom_css.clone(),
    };

    Ok((book, report))
}

fn resolve_cover_file(input_root: &Path, options: &ConvertOptions) -> Option<std::path::PathBuf> {
    if let Some(ref cover) = options.cover {
        let candidate = if cover.is_relative() {
            let joined = input_root.join(cover);
            if joined.exists() {
                joined
            } else {
                cover.clone()
            }
        } else {
            cover.clone()
        };
        return Some(candidate);
    }

    let priority_exts = ["png", "jpg", "jpeg", "gif", "svg"];
    for ext in &priority_exts {
        let candidate = input_root.join(format!("cover.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Ok(entries) = std::fs::read_dir(input_root) {
        let mut matches = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    if stem.eq_ignore_ascii_case("cover") {
                        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                            let ext_lower = ext.to_ascii_lowercase();
                            if let Some(idx) = priority_exts.iter().position(|&e| e == ext_lower) {
                                matches.push((idx, p));
                            }
                        }
                    }
                }
            }
        }
        matches.sort_by_key(|(idx, _)| *idx);
        if let Some((_, p)) = matches.into_iter().next() {
            return Some(p);
        }
    }

    None
}

fn update_toc_titles(entries: &mut [TocEntry], chapters: &[Chapter]) {
    for entry in entries {
        if let Some(ch) = chapters.get(entry.target) {
            if matches!(ch.kind, ChapterKind::Content) {
                entry.title = ch.title.clone();
            }
        }
        update_toc_titles(&mut entry.children, chapters);
    }
}

/// Plans an EPUB conversion from an input folder, returning the planned structure and TOC.
///
/// # Deprecated
///
/// Use [`plan_dir_with_report`] instead to avoid dropping diagnostic warnings collected
/// during directory scanning and structure planning.
///
/// # Examples
///
/// ```no_run
/// # #[allow(deprecated)]
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use wdconv::{plan_dir, ConvertOptions};
///
/// let options = ConvertOptions::builder()
///     .title("My Book")
///     .build()?;
///
/// let plan = plan_dir("source_directory", &options)?;
/// println!("Planned {} entries", plan.entries.len());
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`Error`] if scanning or planning fails.
#[deprecated(
    since = "0.1.0",
    note = "use `plan_dir_with_report` instead to avoid dropping diagnostic warnings"
)]
pub fn plan_dir(input: impl AsRef<Path>, options: &ConvertOptions) -> Result<Plan, Error> {
    plan_dir_with_report(input, options).map(|(plan, _report)| plan)
}

/// Plans an EPUB conversion from an input folder, returning both the planned structure and diagnostic report.
///
/// # Examples
///
/// ```no_run
/// use wdconv::{plan_dir_with_report, ConvertOptions};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let options = ConvertOptions::builder()
///     .title("My Book")
///     .build()?;
///
/// let (plan, report) = plan_dir_with_report("source_directory", &options)?;
/// println!("Planned {} entries with {} warnings", plan.entries.len(), report.warnings.len());
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`Error`] if scanning or planning fails.
pub fn plan_dir_with_report(
    input: impl AsRef<Path>,
    options: &ConvertOptions,
) -> Result<(Plan, Report), Error> {
    let mut report = Report::new();
    let tree = scan_dir(input, options, &mut report)?;
    let plan = create_plan(&tree, options, &mut report)?;
    Ok((plan, report))
}

/// Packages a [`Book`] data structure into an EPUB written to `out`.
///
/// # Examples
///
/// ```no_run
/// use std::io::Cursor;
/// use wdconv::{write_epub, Book, Chapter, ChapterKind, Metadata, TocEntry};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let chapter = Chapter::new(
///     0,
///     ChapterKind::Content,
///     "Chapter 1",
///     "text/ch001.xhtml",
///     r#"<?xml version="1.0" encoding="utf-8"?>
/// <!DOCTYPE html>
/// <html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="en">
/// <head><title>Chapter 1</title></head>
/// <body><h1>Chapter 1</h1><p>Hello world.</p></body>
/// </html>"#,
/// );
///
/// let mut book = Book::new(Metadata::new("My Book", vec!["Author".into()], "en"));
/// book.chapters.push(chapter);
/// book.toc.push(TocEntry::new("Chapter 1", 0));
///
/// let mut buffer = Cursor::new(Vec::new());
/// write_epub(&book, &mut buffer)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns [`Error`] if book validation fails or if writing to the output stream fails.
pub fn write_epub<W: Write + Seek>(book: &Book, out: W) -> Result<(), Error> {
    epub::write_epub(book, out)
}

/// Returns the library version string.
///
/// # Examples
///
/// ```
/// let v = wdconv::version();
/// assert!(!v.is_empty());
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_library_version() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn test_public_api_types() {
        let opts = ConvertOptions::builder()
            .title("Title")
            .author("Author")
            .build()
            .expect("valid options");

        assert_eq!(opts.title, "Title");
        assert_eq!(opts.authors, vec!["Author"]);

        let report = Report::default();
        assert_eq!(report.chapters, 0);
        assert!(!report.has_warnings());

        assert!(validate_bcp47_shape("en-US"));
        assert!(!validate_bcp47_shape("invalid_tag"));
    }

    #[test]
    fn test_build_book_asset_extraction() {
        let temp = tempfile::tempdir().unwrap();
        let in_dir = temp.path().join("in");
        std::fs::create_dir_all(&in_dir).unwrap();
        std::fs::write(
            in_dir.join("01_test.html"),
            "<h1>Test</h1><p><img src=\"img.png\" alt=\"pic\" /></p>",
        )
        .unwrap();
        let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0];
        std::fs::write(in_dir.join("img.png"), png).unwrap();

        let opts = ConvertOptions::builder()
            .title("Asset Test")
            .author("Author")
            .build()
            .unwrap();

        let (book, report) = build_book(&in_dir, &opts).unwrap();
        assert_eq!(report.assets, 1);
        assert_eq!(book.assets.len(), 1);
        assert_eq!(book.assets[0].bytes, png);
    }

    #[test]
    fn test_svg_image_embedding() {
        let temp = tempfile::tempdir().unwrap();
        let in_dir = temp.path().join("in");
        std::fs::create_dir_all(&in_dir).unwrap();
        std::fs::write(
            in_dir.join("01_test.html"),
            "<h1>SVG Test</h1><p><img src=\"vector.svg\" alt=\"A vector graphic\" /></p>",
        )
        .unwrap();
        let svg =
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"50\" height=\"50\"><rect /></svg>";
        std::fs::write(in_dir.join("vector.svg"), svg).unwrap();

        let opts = ConvertOptions::builder()
            .title("SVG Test")
            .author("Author")
            .build()
            .unwrap();

        let (book, report) = build_book(&in_dir, &opts).unwrap();
        assert_eq!(report.assets, 1);
        assert_eq!(book.assets.len(), 1);
        assert_eq!(book.assets[0].media_type, "image/svg+xml");
        assert_eq!(book.assets[0].bytes, svg);
        assert!(doc_contains_img(&book.chapters[0].xhtml));
    }

    fn doc_contains_img(xhtml: &str) -> bool {
        xhtml.contains("src=\"../images/") && xhtml.contains(".svg\" />")
    }

    struct SimpleMdConverter;

    impl FormatConverter for SimpleMdConverter {
        fn name(&self) -> &'static str {
            "markdown"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["md", "markdown"]
        }

        fn to_html(&self, src: &SourceFile, _ctx: &mut Context) -> Result<ConvertedDoc, Error> {
            let content =
                std::fs::read_to_string(&src.path).map_err(|e| Error::io(e, &src.path))?;
            Ok(ConvertedDoc::new(format!(
                "<h1>Heading</h1><p>{content}</p>"
            )))
        }
    }

    #[test]
    fn test_custom_converter_pipeline_integration() {
        let temp = tempfile::tempdir().unwrap();
        let in_dir = temp.path().join("in");
        std::fs::create_dir_all(&in_dir).unwrap();
        std::fs::write(in_dir.join("01_test.md"), "Custom Markdown Content").unwrap();

        let mut registry = ConverterRegistry::with_defaults();
        registry.register(std::sync::Arc::new(SimpleMdConverter));

        let opts = ConvertOptions::builder()
            .title("MD Test")
            .author("Author")
            .converter_registry(registry)
            .build()
            .unwrap();

        let (book, report) = build_book(&in_dir, &opts).unwrap();
        assert_eq!(report.chapters, 1);
        assert_eq!(book.chapters.len(), 1);
        assert!(book.chapters[0].xhtml.contains("Custom Markdown Content"));
    }

    #[test]
    fn test_cover_image_auto_discovery() {
        let temp = tempfile::tempdir().unwrap();
        let in_dir = temp.path().join("in");
        std::fs::create_dir_all(&in_dir).unwrap();
        std::fs::write(in_dir.join("01_test.html"), "<h1>Chapter 1</h1><p>Text</p>").unwrap();
        let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00];
        std::fs::write(in_dir.join("cover.png"), png).unwrap();

        let opts = ConvertOptions::builder()
            .title("Cover Test")
            .author("Author")
            .build()
            .unwrap();

        let (book, report) = build_book(&in_dir, &opts).unwrap();
        assert_eq!(report.chapters, 1);
        assert!(!report.has_warnings());
        assert!(book.metadata.cover.is_some());
        assert_eq!(book.assets.len(), 1);

        let opf = epub::opf::generate_opf(
            &book,
            "urn:uuid:test",
            std::time::SystemTime::UNIX_EPOCH,
            Direction::Auto,
        )
        .unwrap();
        assert!(opf.contains("properties=\"cover-image\""));
    }

    #[test]
    fn test_cover_image_explicit_option() {
        let temp = tempfile::tempdir().unwrap();
        let in_dir = temp.path().join("in");
        std::fs::create_dir_all(&in_dir).unwrap();
        std::fs::write(in_dir.join("01_test.html"), "<h1>Chapter 1</h1><p>Text</p>").unwrap();

        let cover_path = temp.path().join("custom_cover.jpg");
        let jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00];
        std::fs::write(&cover_path, jpg).unwrap();

        let opts = ConvertOptions::builder()
            .title("Cover Test")
            .author("Author")
            .cover(&cover_path)
            .build()
            .unwrap();

        let (book, report) = build_book(&in_dir, &opts).unwrap();
        assert_eq!(report.chapters, 1);
        assert!(!report.has_warnings());
        assert!(book.metadata.cover.is_some());
        assert_eq!(book.assets.len(), 1);
    }

    #[test]
    fn test_cover_image_missing_emits_warning() {
        let temp = tempfile::tempdir().unwrap();
        let in_dir = temp.path().join("in");
        std::fs::create_dir_all(&in_dir).unwrap();
        std::fs::write(in_dir.join("01_test.html"), "<h1>Chapter 1</h1><p>Text</p>").unwrap();

        let opts = ConvertOptions::builder()
            .title("Missing Cover Test")
            .author("Author")
            .cover(in_dir.join("does_not_exist.png"))
            .build()
            .unwrap();

        let (book, report) = build_book(&in_dir, &opts).unwrap();
        assert_eq!(report.chapters, 1);
        assert!(book.metadata.cover.is_none());
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.kind == WarningKind::MissingAsset)
        );
    }
}
