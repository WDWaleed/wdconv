//! String manipulation, natural sorting, and slug generation utilities.

use std::cmp::Ordering;

/// Compares two strings using case-insensitive natural ordering.
///
/// Under natural ordering, numbers embedded in strings are compared numerically,
/// so that `"ch_2"` sorts before `"ch_10"`.
#[must_use]
pub fn compare_natural(a: &str, b: &str) -> Ordering {
    natord::compare_ignore_case(a, b)
}

/// Prettifies a folder name or file stem into a readable display title.
///
/// Rules:
/// 1. Strips a leading numeric ordering prefix (`^\d+[\s._-]+`), but only if
///    non-whitespace content remains.
/// 2. Replaces underscores and hyphens with spaces.
/// 3. Collapses consecutive whitespace characters into a single space.
/// 4. Trims leading and trailing whitespace.
///
/// Note: Preserves character casing as-is to avoid mangling acronyms, proper
/// nouns, and non-English names.
#[must_use]
pub fn prettify_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // Check for leading ordering prefix: digits followed by space, dot, underscore, or hyphen
    let mut remainder = trimmed;
    if let Some(first_non_digit) = trimmed.find(|c: char| !c.is_ascii_digit()) {
        if first_non_digit > 0 {
            let after_digits = &trimmed[first_non_digit..];
            let sep_len = after_digits
                .chars()
                .take_while(|&c| c == ' ' || c == '.' || c == '_' || c == '-')
                .map(char::len_utf8)
                .sum::<usize>();

            if sep_len > 0 {
                let candidate = &after_digits[sep_len..].trim();
                if !candidate.is_empty() {
                    remainder = candidate;
                }
            }
        }
    }

    // Replace underscores and hyphens with spaces, collapse whitespace
    let mut result = String::with_capacity(remainder.len());
    let mut in_whitespace = false;

    for c in remainder.chars() {
        if c == '_' || c == '-' || c.is_whitespace() {
            if !in_whitespace && !result.is_empty() {
                result.push(' ');
                in_whitespace = true;
            }
        } else {
            result.push(c);
            in_whitespace = false;
        }
    }

    result.trim_end().to_string()
}

/// Generates an ASCII URL-safe slug from a title string.
///
/// Characters are folded to ASCII via [`deunicode`], converted to lowercase,
/// non-alphanumeric characters replaced by hyphens, and truncated to `max_len`
/// (default ~40 characters) at a word/hyphen boundary.
#[must_use]
pub fn generate_slug(title: &str, max_len: usize) -> String {
    let ascii_folded = deunicode::deunicode(title);
    let mut raw_slug = String::with_capacity(ascii_folded.len());
    let mut prev_dash = false;

    for c in ascii_folded.chars() {
        if c.is_ascii_alphanumeric() {
            raw_slug.push(c.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !raw_slug.is_empty() {
            raw_slug.push('-');
            prev_dash = true;
        }
    }

    let trimmed = raw_slug.trim_matches('-');
    if trimmed.is_empty() {
        return String::new();
    }

    if trimmed.len() <= max_len {
        return trimmed.to_string();
    }

    // Truncate at word boundary (the last hyphen at or before max_len)
    let candidate = &trimmed[..max_len];
    if let Some(last_dash) = candidate.rfind('-') {
        if last_dash > 0 {
            return candidate[..last_dash].trim_end_matches('-').to_string();
        }
    }

    candidate.trim_end_matches('-').to_string()
}

use sha2::{Digest, Sha256};

/// Computes the standard SHA-256 (FIPS 180-4) hash digest of the input data.
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compare_natural() {
        assert_eq!(compare_natural("ch_2", "ch_10"), Ordering::Less);
        assert_eq!(compare_natural("ch_10", "ch_2"), Ordering::Greater);
        // natord uses leading zeros as a secondary tie-breaker
        assert_eq!(compare_natural("ch_01", "ch_1"), Ordering::Less);
        assert_eq!(compare_natural("CH_2", "ch_2"), Ordering::Equal);
        assert_eq!(compare_natural("01_intro", "02_chapter"), Ordering::Less);
    }

    #[test]
    fn test_prettify_name() {
        assert_eq!(prettify_name("vol_1"), "vol 1");
        assert_eq!(prettify_name("02_the_north"), "the north");
        assert_eq!(prettify_name("01. Introduction"), "Introduction");
        assert_eq!(prettify_name("00-preface"), "preface");
        assert_eq!(prettify_name("ch_01"), "ch 01");
        // Prefix preserved if nothing remains
        assert_eq!(prettify_name("01"), "01");
        // Preserves case
        assert_eq!(prettify_name("01_The_NASA_Project"), "The NASA Project");
    }

    #[test]
    fn test_generate_slug() {
        assert_eq!(generate_slug("My Book", 40), "my-book");
        assert_eq!(
            generate_slug("Vol 1: The Beginning", 40),
            "vol-1-the-beginning"
        );
        assert_eq!(generate_slug("  Spaces & More --- ", 40), "spaces-more");
        assert_eq!(generate_slug("", 40), "");
        assert_eq!(generate_slug("!@#$%", 40), "");

        // Word boundary truncation
        let long_title = "This is a very long title that should definitely be truncated properly";
        let slug = generate_slug(long_title, 30);
        assert!(slug.len() <= 30);
        assert_eq!(slug, "this-is-a-very-long-title");
        assert!(!slug.ends_with('-'));

        // Unicode / CJK transliteration via deunicode
        let cjk_title = "日本語のタイトル";
        let cjk_slug = generate_slug(cjk_title, 40);
        assert!(!cjk_slug.is_empty());
        assert!(
            cjk_slug
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        );
    }

    #[test]
    fn test_sha256() {
        let empty_hash = sha256(b"");
        let empty_hex: String = empty_hash.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            empty_hex,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let hello_hash = sha256(b"hello world");
        let hello_hex: String = hello_hash.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hello_hex,
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }
}
