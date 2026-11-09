//! Internal link resolution, URI scheme filtering, and cross-chapter link rewriting.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::report::{Warning, WarningKind};

/// Decision outcome for handling an `<a>` element's `href` attribute.
#[derive(Debug, PartialEq, Eq)]
pub enum LinkDecision {
    /// Retain the `<a>` tag with the specified (possibly rewritten) `href`.
    Keep(String),
    /// Unwrap the `<a>` element, keeping its text and child elements while emitting a warning.
    Unwrap(Warning),
}

/// Decodes a percent-encoded URL string into a UTF-8 String.
#[must_use]
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h1), Some(h2)) =
                (from_hex_digit(bytes[i + 1]), from_hex_digit(bytes[i + 2]))
            {
                decoded.push((h1 << 4) | h2);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn from_hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Lexically resolves a relative path against a source file's relative directory.
///
/// Returns `None` if the path ascends above the input root directory (via `..`).
#[must_use]
pub fn resolve_relative_path(src_rel_path: Option<&Path>, rel_href: &str) -> Option<PathBuf> {
    let mut stack: Vec<String> = Vec::new();

    if let Some(src) = src_rel_path {
        if let Some(parent) = src.parent() {
            for comp in parent.components() {
                let comp_str = comp.as_os_str().to_string_lossy();
                if !comp_str.is_empty() && comp_str != "." {
                    stack.push(comp_str.to_string());
                }
            }
        }
    }

    for part in rel_href.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            comp => {
                stack.push(comp.to_string());
            }
        }
    }

    let mut result = PathBuf::new();
    for comp in stack {
        result.push(comp);
    }
    Some(result)
}

/// Extracts a URI scheme according to RFC 3986 and RFC 7595 if present.
///
/// Schemes must start with an ASCII letter, be at least two characters long
/// (per RFC 7595 § 3.1, distinguishing schemes from Windows drive letters),
/// and contain only ASCII alphanumeric characters, `+`, `-`, or `.`.
/// Colons appearing after a path delimiter (`/` or `\`), query (`?`), or fragment (`#`)
/// delimiter are treated as path components.
#[must_use]
pub fn extract_scheme(s: &str) -> Option<&str> {
    if s.starts_with("//") {
        return None;
    }
    let colon_pos = s.find(':')?;
    if let Some(slash_pos) = s.find(['/', '\\']) {
        if slash_pos < colon_pos {
            return None;
        }
    }
    if let Some(q_pos) = s.find('?') {
        if q_pos < colon_pos {
            return None;
        }
    }
    if let Some(hash_pos) = s.find('#') {
        if hash_pos < colon_pos {
            return None;
        }
    }
    let scheme = &s[..colon_pos];
    if scheme.len() < 2 {
        return None;
    }
    let mut chars = scheme.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return None,
    }
    if chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
        Some(scheme)
    } else {
        None
    }
}

/// Checks whether a URI scheme is on the EPUB allow-list (`http`, `https`, `mailto`, `tel`).
#[must_use]
pub fn is_allowed_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "mailto" | "tel"
    )
}

fn lookup_path_map<'a>(path_map: &'a HashMap<PathBuf, String>, resolved: &Path) -> Option<&'a str> {
    if let Some(target) = path_map.get(resolved) {
        return Some(target.as_str());
    }
    let fwd_str = resolved.to_string_lossy().replace('\\', "/");
    let fwd_path = PathBuf::from(&fwd_str);
    if let Some(target) = path_map.get(&fwd_path) {
        return Some(target.as_str());
    }
    let bwd_str = resolved.to_string_lossy().replace('/', "\\");
    let bwd_path = PathBuf::from(&bwd_str);
    if let Some(target) = path_map.get(&bwd_path) {
        return Some(target.as_str());
    }
    None
}

/// Resolves an `<a href="...">` target against the publication path map and URI scheme policies.
#[must_use]
pub fn resolve_link(
    raw_href: &str,
    src_rel_path: Option<&Path>,
    path_map: Option<&HashMap<PathBuf, String>>,
    warning_path: Option<&Path>,
) -> LinkDecision {
    let warn_file = warning_path.unwrap_or_else(|| Path::new("")).to_path_buf();

    // 1. Pure fragment links: keep as is
    if raw_href.starts_with('#') {
        return LinkDecision::Keep(raw_href.to_string());
    }

    // 2. Protocol-relative URLs: treat as external, keep as is
    if raw_href.starts_with("//") {
        return LinkDecision::Keep(raw_href.to_string());
    }

    // 3. Scheme check
    if let Some(scheme) = extract_scheme(raw_href) {
        if is_allowed_scheme(scheme) {
            return LinkDecision::Keep(raw_href.to_string());
        }
        return LinkDecision::Unwrap(Warning::with_path(
            warn_file,
            WarningKind::DisallowedScheme,
            format!(
                "Disallowed URI scheme '{scheme}:' in link target '{raw_href}'; link was unwrapped"
            ),
        ));
    }

    // 4. Relative paths: extract fragment and query
    let (path_and_query, fragment) = match raw_href.find('#') {
        Some(pos) => (&raw_href[..pos], Some(&raw_href[pos + 1..])),
        None => (raw_href, None),
    };

    let rel_path_raw = match path_and_query.find('?') {
        Some(pos) => &path_and_query[..pos],
        None => path_and_query,
    };

    if rel_path_raw.is_empty() {
        if let Some(frag) = fragment {
            return LinkDecision::Keep(format!("#{frag}"));
        }
        return LinkDecision::Unwrap(Warning::with_path(
            warn_file,
            WarningKind::BrokenInternalLink,
            "Empty internal link target unwrapped".to_string(),
        ));
    }

    let decoded_path = percent_decode(rel_path_raw);
    let resolved = match resolve_relative_path(src_rel_path, &decoded_path) {
        Some(p) => p,
        None => {
            return LinkDecision::Unwrap(Warning::with_path(
                warn_file,
                WarningKind::BrokenInternalLink,
                format!(
                    "Internal link target '{raw_href}' resolves outside the input root; link was unwrapped"
                ),
            ));
        }
    };

    if let Some(map) = path_map {
        if let Some(epub_path) = lookup_path_map(map, &resolved) {
            let filename = Path::new(epub_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(epub_path);
            let rewritten = match fragment {
                Some(frag) => format!("{filename}#{frag}"),
                None => filename.to_string(),
            };
            return LinkDecision::Keep(rewritten);
        }
    }

    LinkDecision::Unwrap(Warning::with_path(
        warn_file,
        WarningKind::BrokenInternalLink,
        format!("Unresolvable internal link target '{raw_href}' unwrapped"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_percent_decode() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("path%2Fto%2Ffile"), "path/to/file");
        assert_eq!(percent_decode("no_percent"), "no_percent");
        assert_eq!(percent_decode("%C3%A9cole"), "école");
    }

    #[test]
    fn test_extract_scheme() {
        assert_eq!(extract_scheme("https://example.com"), Some("https"));
        assert_eq!(extract_scheme("http://test.org"), Some("http"));
        assert_eq!(extract_scheme("mailto:user@test.org"), Some("mailto"));
        assert_eq!(extract_scheme("tel:+12345678"), Some("tel"));
        assert_eq!(extract_scheme("javascript:alert(1)"), Some("javascript"));
        assert_eq!(extract_scheme("data:text/html,bad"), Some("data"));
        assert_eq!(extract_scheme("file:///etc/hosts"), Some("file"));
        assert_eq!(extract_scheme("//cdn.example.com"), None);
        assert_eq!(extract_scheme("chapter1.html"), None);
        assert_eq!(extract_scheme("path/with:colon.html"), None);
        assert_eq!(extract_scheme("path\\with:colon.html"), None);
        assert_eq!(extract_scheme("123:456/pic.png"), None);
        assert_eq!(extract_scheme("C:/images/pic.png"), None);
        assert_eq!(extract_scheme("C:\\images\\pic.png"), None);
        assert_eq!(extract_scheme("#fragment:1"), None);
    }

    #[test]
    fn test_resolve_relative_path() {
        let src = Path::new("vol_1/ch1.html");
        assert_eq!(
            resolve_relative_path(Some(src), "ch2.html"),
            Some(PathBuf::from("vol_1/ch2.html"))
        );
        assert_eq!(
            resolve_relative_path(Some(src), "../vol_2/ch1.html"),
            Some(PathBuf::from("vol_2/ch1.html"))
        );
        assert_eq!(resolve_relative_path(Some(src), "../../escape.html"), None);
    }

    #[test]
    fn test_resolve_link_allowed_and_disallowed_schemes() {
        assert_eq!(
            resolve_link("#note-1", None, None, None),
            LinkDecision::Keep("#note-1".to_string())
        );
        assert_eq!(
            resolve_link("//cdn.example.com/asset", None, None, None),
            LinkDecision::Keep("//cdn.example.com/asset".to_string())
        );
        assert_eq!(
            resolve_link("https://example.com?q=1#sec", None, None, None),
            LinkDecision::Keep("https://example.com?q=1#sec".to_string())
        );
        assert_eq!(
            resolve_link("mailto:author@example.com", None, None, None),
            LinkDecision::Keep("mailto:author@example.com".to_string())
        );
        assert_eq!(
            resolve_link("tel:+12345678", None, None, None),
            LinkDecision::Keep("tel:+12345678".to_string())
        );

        match resolve_link("javascript:alert(1)", None, None, None) {
            LinkDecision::Unwrap(w) => assert_eq!(w.kind, WarningKind::DisallowedScheme),
            _ => panic!("expected unwrap for javascript:"),
        }

        match resolve_link("data:text/html,bad", None, None, None) {
            LinkDecision::Unwrap(w) => assert_eq!(w.kind, WarningKind::DisallowedScheme),
            _ => panic!("expected unwrap for data:"),
        }

        match resolve_link("file:///etc/passwd", None, None, None) {
            LinkDecision::Unwrap(w) => assert_eq!(w.kind, WarningKind::DisallowedScheme),
            _ => panic!("expected unwrap for file:"),
        }
    }

    #[test]
    fn test_resolve_link_internal_rewriting() {
        let mut path_map = HashMap::new();
        path_map.insert(
            PathBuf::from("01_intro/02_chapter.html"),
            "text/0002_chapter.xhtml".to_string(),
        );
        path_map.insert(
            PathBuf::from("02_main/01_ch.html"),
            "text/0003_main.xhtml".to_string(),
        );

        let src = Path::new("01_intro/01_intro.html");

        // Same section link with fragment
        assert_eq!(
            resolve_link("02_chapter.html#part-1", Some(src), Some(&path_map), None),
            LinkDecision::Keep("0002_chapter.xhtml#part-1".to_string())
        );

        // Cross section link with query stripped
        assert_eq!(
            resolve_link(
                "../02_main/01_ch.html?ref=nav#top",
                Some(src),
                Some(&path_map),
                None
            ),
            LinkDecision::Keep("0003_main.xhtml#top".to_string())
        );

        // Percent-encoded link
        path_map.insert(
            PathBuf::from("01_intro/chapter two.html"),
            "text/0004_two.xhtml".to_string(),
        );
        assert_eq!(
            resolve_link("chapter%20two.html", Some(src), Some(&path_map), None),
            LinkDecision::Keep("0004_two.xhtml".to_string())
        );

        // Broken link -> unwrap
        match resolve_link("missing.html", Some(src), Some(&path_map), None) {
            LinkDecision::Unwrap(w) => assert_eq!(w.kind, WarningKind::BrokenInternalLink),
            _ => panic!("expected unwrap for missing.html"),
        }

        // Outside root -> unwrap
        match resolve_link("../../escape.html", Some(src), Some(&path_map), None) {
            LinkDecision::Unwrap(w) => assert_eq!(w.kind, WarningKind::BrokenInternalLink),
            _ => panic!("expected unwrap for escape.html"),
        }
    }
}
