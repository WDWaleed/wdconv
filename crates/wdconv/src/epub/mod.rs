//! EPUB container packaging and OCF serialization.

use std::collections::HashSet;
use std::io::{Seek, Write};
use tracing::{debug, info};
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::error::Error;
use crate::model::{Book, TocEntry};

pub mod container;
pub mod nav;
pub mod opf;
pub mod template;

/// Validates an in-memory [`Book`] structure before packaging.
///
/// Ensures all publication invariants are satisfied:
/// - Title, author names, and language tag are non-empty
/// - At least one chapter is present in the spine
/// - Chapter paths are non-empty, relative, and unique
/// - Asset paths are non-empty, relative, and unique
/// - Asset media types are non-empty and well-formed
/// - All TOC targets reference existing chapter indices
pub fn validate_book(book: &Book) -> Result<(), Error> {
    if book.metadata.title.trim().is_empty() {
        return Err(Error::Validation("book title cannot be empty".to_string()));
    }

    if book.metadata.authors.is_empty() {
        return Err(Error::Validation(
            "at least one author must be specified".to_string(),
        ));
    }

    for author in &book.metadata.authors {
        if author.trim().is_empty() {
            return Err(Error::Validation("author name cannot be empty".to_string()));
        }
    }

    if book.metadata.language.trim().is_empty() {
        return Err(Error::Validation(
            "language tag cannot be empty".to_string(),
        ));
    }

    if book.chapters.is_empty() {
        return Err(Error::Validation(
            "book must contain at least one chapter in the spine".to_string(),
        ));
    }

    let mut chapter_paths = HashSet::new();
    for (idx, ch) in book.chapters.iter().enumerate() {
        let trimmed_path = ch.path.trim();
        if trimmed_path.is_empty() {
            return Err(Error::Validation(format!(
                "chapter {idx} has an empty path"
            )));
        }
        if trimmed_path.starts_with('/')
            || trimmed_path.starts_with('\\')
            || trimmed_path.contains("..")
        {
            return Err(Error::Validation(format!(
                "chapter path '{trimmed_path}' must be relative and cannot contain parent traversal"
            )));
        }
        if !chapter_paths.insert(trimmed_path.to_string()) {
            return Err(Error::Validation(format!(
                "duplicate chapter path detected: '{trimmed_path}'"
            )));
        }
    }

    let mut asset_paths = HashSet::new();
    for (idx, asset) in book.assets.iter().enumerate() {
        let trimmed_path = asset.path.trim();
        if trimmed_path.is_empty() {
            return Err(Error::Validation(format!("asset {idx} has an empty path")));
        }
        if trimmed_path.starts_with('/')
            || trimmed_path.starts_with('\\')
            || trimmed_path.contains("..")
        {
            return Err(Error::Validation(format!(
                "asset path '{trimmed_path}' must be relative and cannot contain parent traversal"
            )));
        }
        if chapter_paths.contains(trimmed_path) {
            return Err(Error::Validation(format!(
                "asset path '{trimmed_path}' collides with an existing chapter path"
            )));
        }
        if !asset_paths.insert(trimmed_path.to_string()) {
            return Err(Error::Validation(format!(
                "duplicate asset path detected: '{trimmed_path}'"
            )));
        }

        let media_type = asset.media_type.trim();
        if media_type.is_empty() || !media_type.contains('/') {
            return Err(Error::Validation(format!(
                "invalid media type '{media_type}' for asset '{trimmed_path}'"
            )));
        }
    }

    if book.toc.is_empty() {
        return Err(Error::Validation(
            "book table of contents cannot be empty".to_string(),
        ));
    }

    for entry in &book.toc {
        validate_toc_entry(entry, book.chapters.len())?;
    }

    // Guard against pathological recursion depth in nav writers.
    // Programmatically constructed Books bypass create_plan's depth cap,
    // so we enforce a hard ceiling here before serialisation.
    const MAX_TOC_DEPTH: usize = 100;
    let actual_depth = nav::compute_toc_depth(&book.toc);
    if actual_depth > MAX_TOC_DEPTH {
        return Err(Error::Validation(format!(
            "TOC nesting depth {actual_depth} exceeds maximum allowed depth of {MAX_TOC_DEPTH}"
        )));
    }

    Ok(())
}

fn validate_toc_entry(entry: &TocEntry, chapter_count: usize) -> Result<(), Error> {
    if entry.target >= chapter_count {
        return Err(Error::Validation(format!(
            "TOC target chapter index {} is out of bounds (book has {} chapters)",
            entry.target, chapter_count
        )));
    }

    for child in &entry.children {
        validate_toc_entry(child, chapter_count)?;
    }

    Ok(())
}

/// Constant mimetype entry content required by the EPUB OCF specification.
pub const EPUB_MIMETYPE: &[u8] = b"application/epub+zip";

/// Writes the standard `mimetype` and `META-INF/container.xml` entries into the ZIP writer.
///
/// Ensures that `mimetype` is uncompressed (Stored), contains no extra fields, and is the
/// very first entry in the archive.
pub fn write_ocf_container<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    zip_time: Option<zip::DateTime>,
) -> Result<(), Error> {
    // 1. mimetype: FIRST entry, stored (uncompressed), no extra field
    let mut mimetype_options =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    if let Some(zt) = zip_time {
        mimetype_options = mimetype_options.last_modified_time(zt);
    }

    writer
        .start_file("mimetype", mimetype_options)
        .map_err(|e| Error::Packaging(format!("failed to write mimetype entry: {e}")))?;
    writer
        .write_all(EPUB_MIMETYPE)
        .map_err(|e| Error::Packaging(format!("failed to write mimetype data: {e}")))?;

    // 2. META-INF/container.xml: deflated
    let mut deflated_options =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    if let Some(zt) = zip_time {
        deflated_options = deflated_options.last_modified_time(zt);
    }

    writer
        .start_file("META-INF/container.xml", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write container.xml entry: {e}")))?;
    writer
        .write_all(container::CONTAINER_XML.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write container.xml data: {e}")))?;

    Ok(())
}

/// Converts a standard [`std::time::SystemTime`] to [`zip::DateTime`].
///
/// Uses pure `std` arithmetic to avoid pulling in the `time` crate.
#[must_use]
pub fn system_time_to_zip_datetime(t: std::time::SystemTime) -> Option<zip::DateTime> {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (secs / 86_400) as i64;
    let time_of_day = secs % 86_400;
    let h = (time_of_day / 3600) as u8;
    let m = ((time_of_day % 3600) / 60) as u8;
    let s = (time_of_day % 60) as u8;

    // Gregorian calendar from Unix epoch via Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let mo = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
    let y = if mo <= 2 { y + 1 } else { y };

    if !(1980..=2107).contains(&y) {
        return None;
    }
    zip::DateTime::from_date_and_time(y as u16, mo, d, h, m, s).ok()
}

/// Packages a validated [`Book`] structure into an EPUB archive written to `out`.
///
/// # Errors
///
/// Returns [`Error::Validation`] if the book structure is invalid.
/// Returns [`Error::Packaging`] or [`Error::Io`] if writing or compression fails.
pub fn write_epub<W: Write + Seek>(book: &Book, mut out: W) -> Result<(), Error> {
    validate_book(book)?;

    info!(
        title = %book.metadata.title,
        chapters = book.chapters.len(),
        assets = book.assets.len(),
        "packaging EPUB"
    );

    let modified_time = book
        .metadata
        .modified
        .unwrap_or_else(std::time::SystemTime::now);
    let zip_time = system_time_to_zip_datetime(modified_time);
    let direction = book
        .metadata
        .direction
        .unwrap_or(crate::options::Direction::Auto);

    let identifier = opf::resolve_identifier(book, book.metadata.identifier_seed.as_deref());

    let mut writer = ZipWriter::new(&mut out);
    write_ocf_container(&mut writer, zip_time)?;

    // Write OEBPS/content.opf
    let opf_xml = opf::generate_opf(book, &identifier, modified_time, direction)?;
    let mut deflated_options =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    if let Some(zt) = zip_time {
        deflated_options = deflated_options.last_modified_time(zt);
    }

    writer
        .start_file("OEBPS/content.opf", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write content.opf entry: {e}")))?;
    writer
        .write_all(opf_xml.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write content.opf data: {e}")))?;

    // Write OEBPS/nav.xhtml
    let is_rtl = opf::resolve_is_rtl(direction, &book.metadata.language);
    let nav_xhtml = nav::generate_nav_xhtml(book, is_rtl)?;
    writer
        .start_file("OEBPS/nav.xhtml", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write nav.xhtml entry: {e}")))?;
    writer
        .write_all(nav_xhtml.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write nav.xhtml data: {e}")))?;

    // Write OEBPS/toc.ncx
    let toc_ncx = nav::generate_toc_ncx(book, &identifier)?;
    writer
        .start_file("OEBPS/toc.ncx", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write toc.ncx entry: {e}")))?;
    writer
        .write_all(toc_ncx.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write toc.ncx data: {e}")))?;

    // Write OEBPS/styles/main.css
    writer
        .start_file("OEBPS/styles/main.css", deflated_options)
        .map_err(|e| Error::Packaging(format!("failed to write main.css entry: {e}")))?;
    let css_content = match &book.custom_css {
        Some(custom) if !custom.trim().is_empty() => {
            format!(
                "{}\n\n/* Custom Styles */\n{}\n",
                template::DEFAULT_CSS,
                custom.trim()
            )
        }
        _ => template::DEFAULT_CSS.to_string(),
    };
    writer
        .write_all(css_content.as_bytes())
        .map_err(|e| Error::Packaging(format!("failed to write main.css data: {e}")))?;

    // Write all chapter documents
    for ch in &book.chapters {
        let zip_path = format!("OEBPS/{}", ch.path);
        writer
            .start_file(&zip_path, deflated_options)
            .map_err(|e| {
                Error::Packaging(format!("failed to write chapter entry '{zip_path}': {e}"))
            })?;
        writer.write_all(ch.xhtml.as_bytes()).map_err(|e| {
            Error::Packaging(format!("failed to write chapter content '{zip_path}': {e}"))
        })?;
        debug!(path = %zip_path, "wrote chapter");
    }

    // Write all assets
    for asset in &book.assets {
        let zip_path = format!("OEBPS/{}", asset.path);
        writer
            .start_file(&zip_path, deflated_options)
            .map_err(|e| {
                Error::Packaging(format!("failed to write asset entry '{zip_path}': {e}"))
            })?;
        writer.write_all(&asset.bytes).map_err(|e| {
            Error::Packaging(format!("failed to write asset content '{zip_path}': {e}"))
        })?;
        debug!(path = %zip_path, "wrote asset");
    }

    writer
        .finish()
        .map_err(|e| Error::Packaging(format!("failed to finalize EPUB archive: {e}")))?;

    info!("EPUB packaging complete");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Chapter, ChapterKind, Metadata, TocEntry};
    use std::io::Cursor;
    use zip::ZipArchive;

    #[test]
    fn test_validate_book_catches_invalid_target() {
        let mut book = Book::new(Metadata::new("Title", vec!["Author".into()], "en"));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/ch1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.toc.push(TocEntry::new("Invalid", 99));

        let err = validate_book(&book).unwrap_err();
        assert!(matches!(err, Error::Validation(_)));
        assert!(err.to_string().contains("out of bounds"));
    }

    #[test]
    fn test_validate_book_catches_duplicate_paths() {
        let mut book = Book::new(Metadata::new("Title", vec!["Author".into()], "en"));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/ch1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.chapters.push(Chapter {
            id: 1,
            kind: ChapterKind::Content,
            title: "Ch 2".into(),
            path: "text/ch1.xhtml".into(), // Duplicate!
            xhtml: "<html/>".into(),
        });
        book.toc.push(TocEntry::new("Ch 1", 0));

        let err = validate_book(&book).unwrap_err();
        assert!(matches!(err, Error::Validation(_)));
        assert!(err.to_string().contains("duplicate chapter path"));
    }

    #[test]
    fn test_validate_book_catches_empty_language() {
        let mut book = Book::new(Metadata::new("Title", vec!["Author".into()], "   "));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/ch1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.toc.push(TocEntry::new("Ch 1", 0));

        let err = validate_book(&book).unwrap_err();
        assert!(matches!(err, Error::Validation(_)));
        assert!(err.to_string().contains("language tag cannot be empty"));
    }

    #[test]
    fn test_mimetype_is_first_and_stored() {
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut buffer);
            write_ocf_container(&mut writer, None).unwrap();
            writer.finish().unwrap();
        }

        let mut archive = ZipArchive::new(buffer).unwrap();
        assert_eq!(archive.len(), 2);

        {
            let first = archive.by_index(0).unwrap();
            assert_eq!(first.name().unwrap().as_ref(), "mimetype");
            assert_eq!(first.compression(), zip::CompressionMethod::Stored);
            assert_eq!(first.extra_data().map(|d| d.len()).unwrap_or(0), 0);
        }

        {
            let second = archive.by_index(1).unwrap();
            assert_eq!(second.name().unwrap().as_ref(), "META-INF/container.xml");
            assert_eq!(second.compression(), zip::CompressionMethod::Deflated);
        }
    }

    #[test]
    fn test_write_epub_creates_opf_entry() {
        let mut book = Book::new(Metadata::new("OPF Test", vec!["Author".into()], "en"));
        book.metadata.identifier = Some("urn:uuid:11111111-2222-3333-4444-555555555555".into());
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Intro".into(),
            path: "text/0001_intro.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.toc.push(TocEntry::new("Intro", 0));

        let mut buffer = Cursor::new(Vec::new());
        write_epub(&book, &mut buffer).unwrap();

        let mut archive = ZipArchive::new(buffer).unwrap();
        {
            let mut opf_file = archive.by_name("OEBPS/content.opf").unwrap();
            let mut opf_content = String::new();
            std::io::Read::read_to_string(&mut opf_file, &mut opf_content).unwrap();

            assert!(opf_content.contains("<dc:title>OPF Test</dc:title>"));
            assert!(opf_content.contains("11111111-2222-3333-4444-555555555555"));
            assert!(opf_content.contains(r#"<item id="ch0001" href="text/0001_intro.xhtml""#));
        }

        assert!(archive.by_name("OEBPS/nav.xhtml").is_ok());
        assert!(archive.by_name("OEBPS/toc.ncx").is_ok());
        assert!(archive.by_name("OEBPS/styles/main.css").is_ok());
        assert!(archive.by_name("OEBPS/text/0001_intro.xhtml").is_ok());
    }

    #[test]
    fn test_write_epub_with_custom_css() {
        let mut book = Book::new(Metadata::new("CSS Test", vec!["Author".into()], "en"));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/ch1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.toc.push(TocEntry::new("Ch 1", 0));
        book.custom_css = Some("h1 { color: #ff0000; font-family: serif; }".into());

        let mut buffer = Cursor::new(Vec::new());
        write_epub(&book, &mut buffer).unwrap();

        let mut archive = ZipArchive::new(buffer).unwrap();
        let mut css_file = archive.by_name("OEBPS/styles/main.css").unwrap();
        let mut css_content = String::new();
        std::io::Read::read_to_string(&mut css_file, &mut css_content).unwrap();

        assert!(css_content.contains("h1 { color: #ff0000; font-family: serif; }"));
        assert!(css_content.contains("body { margin: 0; padding: 0; line-height: 1.5; }"));
    }

    #[test]
    fn test_validate_book_rejects_excessive_toc_depth() {
        // Build a chain of 101 TocEntry nodes, each nesting the next.
        // This exceeds the MAX_TOC_DEPTH of 100 and must be rejected.
        let mut book = Book::new(Metadata::new("Title", vec!["Author".into()], "en"));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/ch1.xhtml".into(),
            xhtml: "<html/>".into(),
        });

        // Build a 101-deep chain bottom-up.
        let mut deepest = TocEntry::new("Deep", 0);
        for _ in 0..100 {
            let mut parent = TocEntry::new("Parent", 0);
            parent.children.push(deepest);
            deepest = parent;
        }
        book.toc.push(deepest);

        let err = validate_book(&book).unwrap_err();
        assert!(matches!(err, Error::Validation(_)));
        assert!(err.to_string().contains("exceeds maximum allowed depth"));
    }
}
