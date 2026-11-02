//! Document templates and default stylesheet for EPUB publications.

use crate::epub::opf::xml_escape;

/// The standard default CSS stylesheet embedded at `OEBPS/styles/main.css`.
pub const DEFAULT_CSS: &str = r#"body { margin: 0; padding: 0; line-height: 1.5; }

h1, h2, h3, h4, h5, h6 {
  line-height: 1.25;
  margin: 1.5em 0 0.75em;
  break-after: avoid;
  page-break-after: avoid;
}
h1 { font-size: 1.6em; text-align: center; }
h2 { font-size: 1.35em; }
h3 { font-size: 1.15em; }

p { margin: 0 0 1em; }

blockquote { margin: 1em 1.5em; }
pre, code { font-family: monospace; }
pre { white-space: pre-wrap; margin: 1em 0; }
hr { border: 0; border-top: 1px solid currentColor; opacity: 0.3; margin: 2em 0; }

img { max-width: 100%; height: auto; }
figure { margin: 1em 0; text-align: center; }
figcaption { font-size: 0.9em; }

table { border-collapse: collapse; margin: 1em 0; }
th, td { border: 1px solid currentColor; padding: 0.25em 0.5em; }

.section-title { margin-top: 30%; text-align: center; font-size: 1.3em; }
.section-title.depth-1 { font-size: 2em; }
.section-title.depth-2 { font-size: 1.7em; }
.section-title.depth-3 { font-size: 1.45em; }
"#;

/// Wraps sanitized HTML body content into a complete EPUB 3 XHTML document.
#[must_use]
pub fn render_chapter_document(title: &str, body: &str, lang: &str, is_rtl: bool) -> String {
    let esc_title = xml_escape(title);
    let esc_lang = xml_escape(lang);
    let dir_attr = if is_rtl { " dir=\"rtl\"" } else { "" };

    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{esc_lang}" xml:lang="{esc_lang}"{dir_attr}>
<head>
  <meta charset="utf-8"/>
  <title>{esc_title}</title>
  <link rel="stylesheet" type="text/css" href="../styles/main.css"/>
</head>
<body>
{body}
</body>
</html>
"#
    )
}

/// Generates a complete standalone section divider page.
#[must_use]
pub fn render_section_page(title: &str, depth: u8, lang: &str, is_rtl: bool) -> String {
    let esc_title = xml_escape(title);
    let body = format!(r#"<h1 class="section-title depth-{depth}">{esc_title}</h1>"#);
    render_chapter_document(title, &body, lang, is_rtl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_chapter_document() {
        let xhtml = render_chapter_document(
            "Chapter <One>",
            "<p>Hello world &amp; reader</p>",
            "en",
            false,
        );

        assert!(xhtml.contains(r#"<!DOCTYPE html>"#));
        assert!(xhtml.contains(r#"<title>Chapter &lt;One&gt;</title>"#));
        assert!(
            xhtml.contains(r#"<link rel="stylesheet" type="text/css" href="../styles/main.css"/>"#)
        );
        assert!(xhtml.contains(r#"<p>Hello world &amp; reader</p>"#));
        assert!(!xhtml.contains(r#"dir="rtl""#));
    }

    #[test]
    fn test_render_chapter_document_rtl() {
        let xhtml = render_chapter_document("عنوان", "<p>مرحبا</p>", "ar", true);
        assert!(xhtml.contains(r#"dir="rtl""#));
        assert!(xhtml.contains(r#"lang="ar" xml:lang="ar""#));
    }

    #[test]
    fn test_render_section_page() {
        let xhtml = render_section_page("Volume 1: The Beginning", 1, "en", false);
        assert!(xhtml.contains(r#"<title>Volume 1: The Beginning</title>"#));
        assert!(
            xhtml.contains(r#"<h1 class="section-title depth-1">Volume 1: The Beginning</h1>"#)
        );
    }
}
