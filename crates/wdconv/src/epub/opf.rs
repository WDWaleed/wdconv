//! EPUB 3.3 Open Packaging Format (`OEBPS/content.opf`) generator.

use crate::error::Error;
use crate::model::{Book, CustomMeta};
use crate::options::Direction;
use std::fmt::Write as _;
use std::time::SystemTime;
use uuid::Uuid;

/// Helper to escape XML special characters: `&`, `<`, `>`, `"`, and `'`.
#[must_use]
pub fn xml_escape(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Formats a [`SystemTime`] into EPUB 3.3 `dcterms:modified` format: `YYYY-MM-DDThh:mm:ssZ`.
///
/// Uses pure `std` arithmetic to avoid pulling in the `time` crate.
#[must_use]
pub fn format_utc_timestamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Gregorian calendar from Unix epoch (1970-01-01).
    // Algorithm: http://howardhinnant.github.io/date_algorithms.html#civil_from_days
    let days = (secs / 86_400) as i64;
    let time_of_day = secs % 86_400;
    let h = time_of_day / 3600;
    let m = (time_of_day % 3600) / 60;
    let s = time_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };

    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Determines whether a BCP 47 language code is inherently right-to-left.
#[must_use]
pub fn is_rtl_language(lang: &str) -> bool {
    let trimmed = lang.trim();
    let primary = trimmed
        .split('-')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    let is_rtl_primary = matches!(
        primary.as_str(),
        "ar"   // Arabic
        | "he" // Hebrew
        | "iw" // Hebrew (legacy ISO 639-1 code)
        | "fa" // Persian (Farsi)
        | "ur" // Urdu
        | "ps" // Pashto
        | "yi" // Yiddish
        | "ji" // Yiddish (legacy ISO 639-1 code)
        | "ug" // Uyghur
        | "sd" // Sindhi
        | "ckb" // Central Kurdish (Sorani)
        | "syc" // Classical Syriac
        | "syr" // Syriac
        | "arc" // Aramaic
        | "dv" // Divehi / Maldivian
        | "khw" // Khowar
        | "ks" // Kashmiri
    );
    if is_rtl_primary {
        return true;
    }

    // Check for explicit script subtags indicating RTL script (Arab, Hebr, Thaa, Syrc)
    for subtag in trimmed.split('-').skip(1) {
        if subtag.eq_ignore_ascii_case("arab")
            || subtag.eq_ignore_ascii_case("hebr")
            || subtag.eq_ignore_ascii_case("thaa")
            || subtag.eq_ignore_ascii_case("syrc")
        {
            return true;
        }
    }

    false
}

/// Determines whether the publication should be rendered in right-to-left progression.
#[must_use]
pub fn resolve_is_rtl(direction: Direction, language: &str) -> bool {
    match direction {
        Direction::Rtl => true,
        Direction::Ltr => false,
        Direction::Auto => is_rtl_language(language),
    }
}

/// Resolves or generates the unique publication identifier.
///
/// If an explicit identifier is provided on metadata, it is used directly.
/// If an identifier seed is provided, a deterministic UUID v5 is generated.
/// Otherwise, a random UUID v4 identifier is produced.
#[must_use]
pub fn resolve_identifier(book: &Book, seed: Option<&str>) -> String {
    if let Some(ref id) = book.metadata.identifier {
        if !id.trim().is_empty() {
            return id.trim().to_string();
        }
    }

    let effective_seed = seed.or(book.metadata.identifier_seed.as_deref());
    if let Some(seed_str) = effective_seed {
        let v5 = Uuid::new_v5(&Uuid::NAMESPACE_DNS, seed_str.as_bytes());
        return format!("urn:uuid:{v5}");
    }

    let v4 = Uuid::new_v4();
    format!("urn:uuid:{v4}")
}

/// Generates the standard `OEBPS/content.opf` XML document.
///
/// # Errors
///
/// Returns [`Error::Packaging`] if XML formatting fails.
pub fn generate_opf(
    book: &Book,
    identifier: &str,
    modified_time: SystemTime,
    direction: Direction,
) -> Result<String, Error> {
    let mut out = String::new();
    let is_rtl = resolve_is_rtl(direction, &book.metadata.language);
    let lang = xml_escape(&book.metadata.language);

    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="{lang}">"#
    );

    // 1. Metadata section
    out.push_str("  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    let _ = writeln!(
        out,
        "    <dc:identifier id=\"book-id\">{}</dc:identifier>",
        xml_escape(identifier)
    );
    let _ = writeln!(
        out,
        "    <dc:title>{}</dc:title>",
        xml_escape(&book.metadata.title)
    );

    for author in &book.metadata.authors {
        let _ = writeln!(out, "    <dc:creator>{}</dc:creator>", xml_escape(author));
    }

    let _ = writeln!(out, "    <dc:language>{lang}</dc:language>");

    let modified_str = format_utc_timestamp(modified_time);
    let _ = writeln!(
        out,
        "    <meta property=\"dcterms:modified\">{modified_str}</meta>"
    );

    if let Some(ref desc) = book.metadata.description {
        let _ = writeln!(
            out,
            "    <dc:description>{}</dc:description>",
            xml_escape(desc)
        );
    }
    if let Some(ref publ) = book.metadata.publisher {
        let _ = writeln!(out, "    <dc:publisher>{}</dc:publisher>", xml_escape(publ));
    }
    if let Some(ref date) = book.metadata.date {
        let _ = writeln!(out, "    <dc:date>{}</dc:date>", xml_escape(date));
    }
    if let Some(ref rights) = book.metadata.rights {
        let _ = writeln!(out, "    <dc:rights>{}</dc:rights>", xml_escape(rights));
    }

    for meta in &book.metadata.custom {
        write_custom_meta(&mut out, meta);
    }

    out.push_str("  </metadata>\n");

    // 2. Manifest section
    out.push_str("  <manifest>\n");
    out.push_str(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n",
    );
    out.push_str(
        "    <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n",
    );
    out.push_str("    <item id=\"css\" href=\"styles/main.css\" media-type=\"text/css\"/>\n");

    let cover_path = book.metadata.cover.as_ref().map(|c| c.as_str());

    for (i, ch) in book.chapters.iter().enumerate() {
        let _ = writeln!(
            out,
            "    <item id=\"ch{:04}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
            i + 1,
            xml_escape(&ch.path)
        );
    }

    for (i, asset) in book.assets.iter().enumerate() {
        let is_cover = cover_path.is_some_and(|cp| cp == asset.path);
        let cover_attr = if is_cover {
            " properties=\"cover-image\""
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "    <item id=\"asset_{:04}\" href=\"{}\" media-type=\"{}\"{cover_attr}/>",
            i + 1,
            xml_escape(&asset.path),
            xml_escape(&asset.media_type)
        );
    }
    out.push_str("  </manifest>\n");

    // 3. Spine section
    if is_rtl {
        out.push_str("  <spine toc=\"ncx\" page-progression-direction=\"rtl\">\n");
    } else {
        out.push_str("  <spine toc=\"ncx\">\n");
    }

    for i in 0..book.chapters.len() {
        let _ = writeln!(out, "    <itemref idref=\"ch{:04}\"/>", i + 1);
    }
    out.push_str("  </spine>\n");

    out.push_str("</package>\n");
    Ok(out)
}

fn write_custom_meta(out: &mut String, meta: &CustomMeta) {
    let prop = xml_escape(&meta.property);
    let val = xml_escape(&meta.value);
    if let Some(ref refines) = meta.refines {
        let ref_esc = xml_escape(refines);
        let _ = writeln!(
            out,
            "    <meta property=\"{prop}\" refines=\"#{ref_esc}\">{val}</meta>"
        );
    } else {
        let _ = writeln!(out, "    <meta property=\"{prop}\">{val}</meta>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Chapter, ChapterKind, Metadata};
    use std::time::UNIX_EPOCH;

    #[test]
    fn test_opf_generation_basic() {
        let mut book = Book::new(Metadata::new(
            "Test & Story",
            vec!["Author 1".into(), "Author 2".into()],
            "en",
        ));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/0001_intro.xhtml".into(),
            xhtml: "<html/>".into(),
        });

        let opf = generate_opf(
            &book,
            "urn:uuid:12345678-1234-5678-1234-567812345678",
            UNIX_EPOCH,
            Direction::Ltr,
        )
        .unwrap();

        assert!(opf.contains(r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="en">"#));
        assert!(opf.contains("<dc:identifier id=\"book-id\">urn:uuid:12345678-1234-5678-1234-567812345678</dc:identifier>"));
        assert!(opf.contains("<dc:title>Test &amp; Story</dc:title>"));
        assert!(opf.contains("<dc:creator>Author 1</dc:creator>"));
        assert!(opf.contains("<dc:creator>Author 2</dc:creator>"));
        assert!(opf.contains("<meta property=\"dcterms:modified\">1970-01-01T00:00:00Z</meta>"));
        assert!(opf.contains(r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#));
        assert!(
            opf.contains(
                r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#
            )
        );
        assert!(opf.contains(
            r#"<item id="ch0001" href="text/0001_intro.xhtml" media-type="application/xhtml+xml"/>"#
        ));
        assert!(opf.contains(r#"<spine toc="ncx">"#));
        assert!(opf.contains(r#"<itemref idref="ch0001"/>"#));
    }

    #[test]
    fn test_opf_rtl_progression() {
        let mut book = Book::new(Metadata::new("Arabic Book", vec!["Author".into()], "ar"));
        book.chapters.push(Chapter {
            id: 0,
            kind: ChapterKind::Content,
            title: "Ch 1".into(),
            path: "text/0001_intro.xhtml".into(),
            xhtml: "<html/>".into(),
        });

        let opf = generate_opf(
            &book,
            "urn:uuid:12345678-1234-5678-1234-567812345678",
            UNIX_EPOCH,
            Direction::Auto,
        )
        .unwrap();

        assert!(opf.contains(r#"<spine toc="ncx" page-progression-direction="rtl">"#));
    }

    #[test]
    fn test_uuid_generation_v4_and_v5() {
        let book = Book::new(Metadata::new("Title", vec!["Author".into()], "en"));
        let v4 = resolve_identifier(&book, None);
        assert!(v4.starts_with("urn:uuid:"));
        assert_eq!(v4.len(), 45); // "urn:uuid:" (9) + 36 UUID chars

        let v5_a = resolve_identifier(&book, Some("seed-value"));
        let v5_b = resolve_identifier(&book, Some("seed-value"));
        assert_eq!(v5_a, v5_b);
        assert!(v5_a.starts_with("urn:uuid:"));

        // Metadata identifier_seed fallback
        let mut book_with_seed = Book::new(Metadata::new("Title", vec!["Author".into()], "en"));
        book_with_seed.metadata.identifier_seed = Some("metadata-seed".into());
        let v5_meta_1 = resolve_identifier(&book_with_seed, None);
        let v5_meta_2 = resolve_identifier(&book_with_seed, None);
        assert_eq!(v5_meta_1, v5_meta_2);
        assert!(v5_meta_1.starts_with("urn:uuid:"));
    }
}
