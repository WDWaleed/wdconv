//! EPUB 3.3 Navigation Document (`nav.xhtml`) and EPUB 2 NCX (`toc.ncx`) generators.

use crate::epub::opf::xml_escape;
use crate::error::Error;
use crate::model::{Book, TocEntry};
use std::fmt::Write as _;

/// Computes the maximum hierarchical depth of a list of [`TocEntry`] nodes.
///
/// A flat list has depth 1. Nested child entries recursively increase the depth.
#[must_use]
pub fn compute_toc_depth(entries: &[TocEntry]) -> usize {
    fn entry_depth(entry: &TocEntry) -> usize {
        1 + entry.children.iter().map(entry_depth).max().unwrap_or(0)
    }

    entries.iter().map(entry_depth).max().unwrap_or(1).max(1)
}

/// Generates the EPUB 3.3 Navigation Document (`OEBPS/nav.xhtml`).
///
/// # Errors
///
/// Returns [`Error::Packaging`] if XML formatting fails or TOC references are invalid.
pub fn generate_nav_xhtml(book: &Book, is_rtl: bool) -> Result<String, Error> {
    let mut out = String::new();
    let lang = xml_escape(&book.metadata.language);
    let dir_attr = if is_rtl { " dir=\"rtl\"" } else { "" };

    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    out.push_str("<!DOCTYPE html>\n");
    let _ = writeln!(
        out,
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{lang}" xml:lang="{lang}"{dir_attr}>"#
    );
    out.push_str("<head><meta charset=\"utf-8\"/><title>Contents</title></head>\n");
    out.push_str("<body>\n");
    out.push_str("  <nav epub:type=\"toc\" id=\"toc\">\n");
    out.push_str("    <h1>Contents</h1>\n");

    out.push_str("    <ol>\n");
    for entry in &book.toc {
        write_nav_entry(&mut out, entry, book, 3)?;
    }
    out.push_str("    </ol>\n");

    out.push_str("  </nav>\n");
    out.push_str("</body>\n");
    out.push_str("</html>\n");

    Ok(out)
}

fn write_nav_entry(
    out: &mut String,
    entry: &TocEntry,
    book: &Book,
    indent: usize,
) -> Result<(), Error> {
    let chapter = book.chapters.get(entry.target).ok_or_else(|| {
        Error::Packaging(format!(
            "invalid TOC target chapter index: {}",
            entry.target
        ))
    })?;

    let href = if let Some(ref frag) = entry.fragment {
        format!("{}#{}", chapter.path, xml_escape(frag))
    } else {
        chapter.path.clone()
    };

    let spaces = "  ".repeat(indent);
    let title = xml_escape(&entry.title);

    if entry.children.is_empty() {
        let _ = writeln!(out, "{spaces}<li><a href=\"{href}\">{title}</a></li>");
    } else {
        let _ = writeln!(out, "{spaces}<li>");
        let _ = writeln!(out, "{spaces}  <a href=\"{href}\">{title}</a>");
        let _ = writeln!(out, "{spaces}  <ol>");
        for child in &entry.children {
            write_nav_entry(out, child, book, indent + 2)?;
        }
        let _ = writeln!(out, "{spaces}  </ol>");
        let _ = writeln!(out, "{spaces}</li>");
    }

    Ok(())
}

/// Generates the EPUB 2 NCX compatibility document (`OEBPS/toc.ncx`).
///
/// # Errors
///
/// Returns [`Error::Packaging`] if XML formatting fails or TOC references are invalid.
pub fn generate_toc_ncx(book: &Book, identifier: &str) -> Result<String, Error> {
    let mut out = String::new();
    let depth = compute_toc_depth(&book.toc);
    let title = xml_escape(&book.metadata.title);
    let uid = xml_escape(identifier);

    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    out.push_str("<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n");
    out.push_str("  <head>\n");
    let _ = writeln!(out, "    <meta name=\"dtb:uid\" content=\"{uid}\"/>");
    let _ = writeln!(out, "    <meta name=\"dtb:depth\" content=\"{depth}\"/>");
    out.push_str("    <meta name=\"dtb:totalPageCount\" content=\"0\"/>\n");
    out.push_str("    <meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n");
    out.push_str("  </head>\n");

    let _ = writeln!(out, "  <docTitle><text>{title}</text></docTitle>");
    out.push_str("  <navMap>\n");

    let mut play_order = 1;
    for entry in &book.toc {
        write_ncx_nav_point(&mut out, entry, book, &mut play_order, 2)?;
    }

    out.push_str("  </navMap>\n");
    out.push_str("</ncx>\n");

    Ok(out)
}

fn write_ncx_nav_point(
    out: &mut String,
    entry: &TocEntry,
    book: &Book,
    play_order: &mut usize,
    indent: usize,
) -> Result<(), Error> {
    let current_order = *play_order;
    *play_order += 1;

    let chapter = book.chapters.get(entry.target).ok_or_else(|| {
        Error::Packaging(format!(
            "invalid TOC target chapter index: {}",
            entry.target
        ))
    })?;

    let href = if let Some(ref frag) = entry.fragment {
        format!("{}#{}", chapter.path, xml_escape(frag))
    } else {
        chapter.path.clone()
    };

    let spaces = "  ".repeat(indent);
    let title = xml_escape(&entry.title);

    let _ = writeln!(
        out,
        "{spaces}<navPoint id=\"np-{current_order}\" playOrder=\"{current_order}\">"
    );
    let _ = writeln!(out, "{spaces}  <navLabel><text>{title}</text></navLabel>");
    let _ = writeln!(out, "{spaces}  <content src=\"{href}\"/>");

    for child in &entry.children {
        write_ncx_nav_point(out, child, book, play_order, indent + 1)?;
    }

    let _ = writeln!(out, "{spaces}</navPoint>");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Chapter, ChapterKind, Metadata};

    fn sample_book() -> Book {
        let mut book = Book::new(Metadata::new("Deep & Story", vec!["Author".into()], "en"));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Preface".into(),
            path: "text/0001_preface.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.chapters.push(Chapter {
            id: 1,
            kind: ChapterKind::SectionPage { depth: 1 },
            title: "Vol 1".into(),
            path: "text/0002_vol-1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.chapters.push(Chapter {
            id: 2,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/0003_ch1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.chapters.push(Chapter {
            id: 3,
            kind: ChapterKind::SectionPage { depth: 2 },
            title: "Arc 1".into(),
            path: "text/0004_arc-1.xhtml".into(),
            xhtml: "<html/>".into(),
        });
        book.chapters.push(Chapter {
            id: 4,
            kind: ChapterKind::Content,
            title: "SubCh".into(),
            path: "text/0005_subch.xhtml".into(),
            xhtml: "<html/>".into(),
        });

        let mut vol1 = TocEntry::new("Vol 1", 1);
        vol1.children.push(TocEntry::new("Ch 1", 2));

        let mut arc1 = TocEntry::new("Arc 1", 3);
        arc1.children.push(TocEntry::new("SubCh", 4));
        vol1.children.push(arc1);

        book.toc.push(TocEntry::new("Preface", 0));
        book.toc.push(vol1);

        book
    }

    #[test]
    fn test_compute_toc_depth() {
        let book = sample_book();
        // Root entries: Preface (depth 1), Vol 1 (depth 1 + max(Ch 1 (0), Arc 1 (1 + SubCh(0) = 1) = 2) = 3)
        assert_eq!(compute_toc_depth(&book.toc), 3);
    }

    #[test]
    fn test_generate_nav_xhtml() {
        let book = sample_book();
        let nav = generate_nav_xhtml(&book, false).unwrap();

        assert!(nav.contains(r#"<nav epub:type="toc" id="toc">"#));
        assert!(nav.contains(r#"<li><a href="text/0001_preface.xhtml">Preface</a></li>"#));
        assert!(nav.contains(r#"<a href="text/0002_vol-1.xhtml">Vol 1</a>"#));
        assert!(nav.contains(r#"<a href="text/0004_arc-1.xhtml">Arc 1</a>"#));
        assert!(nav.contains(r#"<li><a href="text/0005_subch.xhtml">SubCh</a></li>"#));
    }

    #[test]
    fn test_generate_toc_ncx() {
        let book = sample_book();
        let ncx = generate_toc_ncx(&book, "urn:uuid:test-1234").unwrap();

        assert!(ncx.contains(r#"<meta name="dtb:uid" content="urn:uuid:test-1234"/>"#));
        assert!(ncx.contains(r#"<meta name="dtb:depth" content="3"/>"#));
        assert!(ncx.contains(r#"<docTitle><text>Deep &amp; Story</text></docTitle>"#));

        assert!(ncx.contains(r#"<navPoint id="np-1" playOrder="1">"#));
        assert!(ncx.contains(r#"<content src="text/0001_preface.xhtml"/>"#));

        assert!(ncx.contains(r#"<navPoint id="np-2" playOrder="2">"#));
        assert!(ncx.contains(r#"<content src="text/0002_vol-1.xhtml"/>"#));

        // Ensure playOrder increments sequentially across depth
        assert!(ncx.contains(r#"<navPoint id="np-3" playOrder="3">"#));
        assert!(ncx.contains(r#"<navPoint id="np-4" playOrder="4">"#));
        assert!(ncx.contains(r#"<navPoint id="np-5" playOrder="5">"#));
    }
}
