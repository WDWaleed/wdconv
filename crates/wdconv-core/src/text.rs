//! Text utilities shared by all crates.

use std::cmp::Ordering;

/// Natural, case-insensitive ordering: digit runs compare numerically
/// (`2_a` < `10_a`), everything else compares case-insensitively; the raw strings break ties
/// so the order is total and deterministic.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (mut xs, mut ys) = (String::new(), String::new());
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    xs.push(c);
                    ai.next();
                }
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    ys.push(c);
                    bi.next();
                }
                let (xt, yt) = (xs.trim_start_matches('0'), ys.trim_start_matches('0'));
                let ord = xt.len().cmp(&yt.len()).then_with(|| xt.cmp(yt));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Generate a URL-safe slug from heading text.
/// Lowercases ASCII letters, replaces non-alphanumeric (including non-ASCII) with hyphens,
/// collapses runs, strips leading/trailing hyphens. Returns `"h"` for empty input.
pub fn slug(text: &str) -> String {
    let mut s = String::new();
    let mut last_hyphen = true; // suppress leading hyphens
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
            last_hyphen = false;
        } else if !last_hyphen && !s.is_empty() {
            s.push('-');
            last_hyphen = true;
        }
    }
    if s.ends_with('-') {
        s.pop();
    }
    if s.is_empty() {
        s.push('h');
    }
    s
}

/// `vol_1` -> `Vol 1`, `02-the-journey` -> `The journey`. Used only as a fallback title.
pub fn humanize(stem: &str) -> String {
    let trimmed =
        stem.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '_' | '-' | '.' | ' '));
    let base = if trimmed.is_empty() { stem } else { trimmed };
    let spaced: String = base
        .chars()
        .map(|c| if matches!(c, '_' | '-') { ' ' } else { c })
        .collect();
    let mut chars = spaced.trim().chars();
    match chars.next() {
        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// Escape text for XML/XHTML content. Characters that are illegal in XML 1.0 are replaced by U+FFFD.
pub fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if !is_xml_char(c) => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
}

/// Escape text for a double-quoted XML attribute value.
pub fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if !is_xml_char(c) => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
}

pub fn xml_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    escape_text(s, &mut o);
    o
}

pub fn xml_attr(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    escape_attr(s, &mut o);
    o
}

/// Make an arbitrary label usable as an XML `id` (NCName): letters, digits, `_`, `-`, `.`.
pub fn ncname(prefix: &str, raw: &str) -> String {
    let mut s = String::from(prefix);
    for c in raw.chars() {
        s.push(if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            c
        } else {
            '_'
        });
    }
    s
}

/// `YYYY-MM-DDThh:mm:ssZ` for a Unix timestamp (UTC), without external date crates.
pub fn iso8601_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec![
            "10_ten",
            "2_two",
            "1_one",
            "02_b",
            "Chapter 10",
            "chapter 9",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            [
                "1_one",
                "02_b",
                "2_two",
                "10_ten",
                "chapter 9",
                "Chapter 10"
            ]
        );
    }

    #[test]
    fn escaping() {
        assert_eq!(xml_text("a < b & c > d"), "a &lt; b &amp; c &gt; d");
        assert_eq!(xml_attr("say \"hi\"\n"), "say &quot;hi&quot; ");
        assert_eq!(xml_text("bad\u{0}char"), "bad\u{FFFD}char");
    }

    #[test]
    fn humanize_names() {
        assert_eq!(humanize("vol_1"), "Vol 1");
        assert_eq!(humanize("02-the-journey"), "The journey");
        assert_eq!(humanize("2024"), "2024");
    }

    #[test]
    fn timestamp() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00Z");
    }
}

/// URL allow-list for links (S-14/S-16). Allowed: fragments, relative references, and the
/// schemes `http`, `https`, `mailto`, `tel`. Everything else (`javascript:`, `data:`, `file:`,
/// `vbscript:` ...) is rejected. Control characters and whitespace before the scheme are
/// rejected too, because browsers strip them (`java\tscript:`).
pub fn url_is_safe(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() {
        return false;
    }
    if u.chars().any(|c| c.is_control()) {
        return false;
    }
    match u.find([':', '/', '?', '#']) {
        Some(i) if u.as_bytes()[i] == b':' => {
            matches!(
                u[..i].to_ascii_lowercase().as_str(),
                "http" | "https" | "mailto" | "tel"
            )
        }
        _ => true, // relative reference or fragment
    }
}

/// True if the reference has a URL scheme (`http:`, `data:`, `C:`...).
pub fn url_has_scheme(url: &str) -> bool {
    match url.find([':', '/', '?', '#']) {
        Some(i) => url.as_bytes()[i] == b':',
        None => false,
    }
}

/// Minimal percent-decoder for local file references (`my%20pic.png`).
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (
                (b[i + 1] as char).to_digit(16),
                (b[i + 2] as char).to_digit(16),
            ) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod url_tests {
    use super::*;
    #[test]
    fn url_policy() {
        for ok in [
            "http://a.b/c",
            "HTTPS://x",
            "mailto:a@b.c",
            "#frag",
            "ch2.xhtml#x",
            "../a/b.md",
            "/abs/path",
            "?q=1",
        ] {
            assert!(url_is_safe(ok), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:x",
            "data:text/html,x",
            "file:///etc/passwd",
            "vbscript:x",
            "java\tscript:x",
            "",
            "  ",
            "\u{1}http://x",
        ] {
            assert!(!url_is_safe(bad), "{bad:?}");
        }
        assert_eq!(percent_decode("a%20b%2Fc%zz%4"), "a b/c%zz%4");
        assert!(url_has_scheme("C:\\x") && url_has_scheme("data:x") && !url_has_scheme("a/b:c"));
    }
}
