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

/// Computes the standard SHA-256 (FIPS 180-4) hash digest of the input data.
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() + 8) % 64 != 0 {
        msg.push(0x00);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, val) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&val.to_be_bytes());
    }
    out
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
