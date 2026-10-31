//! HTML format converter with charset detection and decoding.

use crate::convert::{Context, ConvertedDoc, FormatConverter};
use crate::error::Error;
use crate::model::SourceFile;
use crate::report::{Warning, WarningKind};

/// Converter for HTML, HTM, and XHTML source documents.
#[derive(Debug, Default)]
pub struct HtmlConverter;

impl HtmlConverter {
    /// Creates a new HTML format converter.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl FormatConverter for HtmlConverter {
    fn name(&self) -> &'static str {
        "html"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["html", "htm", "xhtml"]
    }

    fn to_html(&self, src: &SourceFile, ctx: &mut Context) -> Result<ConvertedDoc, Error> {
        let bytes = src.read().map_err(|e| {
            Error::Conversion(format!("failed to read file '{}': {e}", src.path.display()))
        })?;

        let (encoding, is_fallback) = detect_encoding(&bytes);

        if is_fallback {
            ctx.report.push_warning(Warning::with_path(
                src.path.clone(),
                WarningKind::CharsetDetectionFallback,
                format!(
                    "Character set detection fell back to guessed encoding '{}'",
                    encoding.name()
                ),
            ));
        }

        let (cow, _, had_errors) = encoding.decode(&bytes);
        if had_errors {
            ctx.report.push_warning(Warning::with_path(
                src.path.clone(),
                WarningKind::Other,
                format!(
                    "Encountered unmappable characters while decoding with '{}'",
                    encoding.name()
                ),
            ));
        }

        Ok(ConvertedDoc::new(cow.into_owned()))
    }
}

/// Detects the character encoding of the given byte slice.
/// Returns the detected encoding and whether it was an unconfirmed heuristic guess.
pub fn detect_encoding(bytes: &[u8]) -> (&'static encoding_rs::Encoding, bool) {
    // 1. Detect Byte Order Mark (BOM)
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (encoding_rs::UTF_8, false);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (encoding_rs::UTF_16BE, false);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (encoding_rs::UTF_16LE, false);
    }

    // 2. Scan initial ~1024 bytes for <meta charset="..."> or <meta http-equiv="...">
    let scan_limit = bytes.len().min(1024);
    let sample = &bytes[..scan_limit];

    if let Some(enc) = scan_meta_charset(sample) {
        return (enc, false);
    }

    // 3. Fallback to chardetng heuristic detector
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let (guessed, is_reliable) = detector.guess_assess(None, true);
    (guessed, !is_reliable)
}

/// Inspects ASCII sample for <meta> charset declarations.
fn scan_meta_charset(sample: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    // Convert ASCII characters to lowercase for case-insensitive scanning
    let text: String = sample
        .iter()
        .map(|&b| {
            if b.is_ascii() {
                (b as char).to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();

    // Pattern 1: <meta charset="utf-8">
    let mut rest = text.as_str();
    while let Some(meta_idx) = rest.find("<meta") {
        let tag_rest = &rest[meta_idx + 5..];
        let tag_end = tag_rest.find('>').unwrap_or(tag_rest.len());
        let meta_tag = &tag_rest[..tag_end];

        if let Some(label) = extract_attr_value(meta_tag, "charset") {
            if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
                return Some(enc);
            }
        }

        // Pattern 2: <meta http-equiv="content-type" content="text/html; charset=utf-8">
        if extract_attr_value(meta_tag, "http-equiv")
            .map(|v| v.eq_ignore_ascii_case("content-type"))
            .unwrap_or(false)
        {
            if let Some(content) = extract_attr_value(meta_tag, "content") {
                if let Some(charset_idx) = content.to_ascii_lowercase().find("charset=") {
                    let mut charset_val = &content[charset_idx + 8..];
                    charset_val = charset_val.trim_matches(|c: char| {
                        c.is_whitespace() || c == '\'' || c == '"' || c == ';'
                    });
                    if let Some(enc) = encoding_rs::Encoding::for_label(charset_val.as_bytes()) {
                        return Some(enc);
                    }
                }
            }
        }

        rest = &tag_rest[tag_end..];
    }

    None
}

/// Extracts the attribute value for a given attribute name from an HTML tag string.
fn extract_attr_value<'a>(tag: &'a str, attr_name: &str) -> Option<&'a str> {
    let mut search = tag;
    while let Some(idx) = search.find(attr_name) {
        let after_name = &search[idx + attr_name.len()..];
        let trimmed = after_name.trim_start();
        if let Some(rest) = trimmed.strip_prefix('=') {
            let after_eq = rest.trim_start();
            if let Some(stripped) = after_eq.strip_prefix('"') {
                let end = stripped.find('"').unwrap_or(stripped.len());
                return Some(&stripped[..end]);
            } else if let Some(stripped) = after_eq.strip_prefix('\'') {
                let end = stripped.find('\'').unwrap_or(stripped.len());
                return Some(&stripped[..end]);
            } else {
                let end = after_eq
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .unwrap_or(after_eq.len());
                return Some(&after_eq[..end]);
            }
        }
        search = &after_name[1..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_bom() {
        let utf8_bom = b"\xEF\xBB\xBF<!DOCTYPE html><html></html>";
        assert_eq!(detect_encoding(utf8_bom).0, encoding_rs::UTF_8);

        let utf16le = b"\xFF\xFE<\x00h\x00t\x00m\x00l\x00>\x00";
        assert_eq!(detect_encoding(utf16le).0, encoding_rs::UTF_16LE);

        let utf16be = b"\xFE\xFF\x00<\x00h\x00t\x00m\x00l\x00>";
        assert_eq!(detect_encoding(utf16be).0, encoding_rs::UTF_16BE);
    }

    #[test]
    fn test_detect_meta_charset() {
        let html1 = b"<html><head><meta charset=\"windows-1252\"></head></html>";
        assert_eq!(detect_encoding(html1).0, encoding_rs::WINDOWS_1252);

        let html2 = b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=shift_jis\"></head></html>";
        assert_eq!(detect_encoding(html2).0, encoding_rs::SHIFT_JIS);
    }
}
