use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubSuperToken<'a> {
    Text(&'a str),
    Superscript(Cow<'a, str>),
    Subscript(Cow<'a, str>),
}

/// Parse `^superscript^` and `~subscript~` in a text run according to Pandoc rules:
/// - Delimiters: `^` for superscript, `~` for subscript.
/// - Unescaped spaces inside invalidate the span (e.g. `^a b^` is not superscript).
/// - Escaped spaces `\ ` are allowed and unescaped to ` ` (e.g. `P~a\ b~` -> `P<sub>a b</sub>`).
/// - Opening delimiter cannot be immediately followed by whitespace.
/// - Closing delimiter cannot be immediately preceded by whitespace.
/// - Delimiters preceded by backslash are escaped and not treated as delimiters.
pub fn parse_sub_super<'a>(src: &'a str) -> Vec<SubSuperToken<'a>> {
    if !src.contains('^') && !src.contains('~') {
        return vec![SubSuperToken::Text(src)];
    }

    let mut tokens = Vec::new();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut text_start = 0;

    while i < len {
        let b = bytes[i];
        if (b == b'^' || b == b'~') && !is_escaped(bytes, i) {
            // Check that it's not a doubled delimiter like `~~`
            if i + 1 < len && bytes[i + 1] == b {
                i += 2;
                continue;
            }

            // Opening delimiter must not be followed by whitespace, closing delimiter, or EOF
            if i + 1 < len && !bytes[i + 1].is_ascii_whitespace() && bytes[i + 1] != b {
                let delim = b;
                let start_content = i + 1;
                let mut j = start_content;
                let mut found_close = None;
                let max_j = (start_content + 1024).min(len);

                while j < max_j {
                    if bytes[j] == b'\\' {
                        // Skip escaped character (e.g. `\ ` or `\^` or `\~`)
                        j += 2;
                        continue;
                    }

                    if bytes[j].is_ascii_whitespace() {
                        // Unescaped whitespace inside: invalidates the subscript/superscript
                        break;
                    }

                    if bytes[j] == delim && !is_escaped(bytes, j) {
                        // Closing delimiter cannot be preceded by whitespace (already checked by loop)
                        // and inner content cannot be empty (j > start_content)
                        if j > start_content {
                            found_close = Some(j);
                        }
                        break;
                    }

                    j += 1;
                }

                if let Some(close_idx) = found_close {
                    // Push preceding text if any
                    if i > text_start {
                        tokens.push(SubSuperToken::Text(&src[text_start..i]));
                    }

                    let raw_inner = &src[start_content..close_idx];
                    let unescaped = unescape_spaces(raw_inner);

                    if delim == b'^' {
                        tokens.push(SubSuperToken::Superscript(unescaped));
                    } else {
                        tokens.push(SubSuperToken::Subscript(unescaped));
                    }

                    i = close_idx + 1;
                    text_start = i;
                    continue;
                }
            }
        }

        i += 1;
    }

    if text_start < len {
        tokens.push(SubSuperToken::Text(&src[text_start..]));
    }

    tokens
}

fn is_escaped(bytes: &[u8], idx: usize) -> bool {
    let mut count = 0;
    let mut k = idx;
    while k > 0 && bytes[k - 1] == b'\\' {
        count += 1;
        k -= 1;
    }
    count % 2 == 1
}

fn unescape_spaces<'a>(s: &'a str) -> Cow<'a, str> {
    if !s.contains("\\ ") {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.replace("\\ ", " "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_subscript_superscript_basic() {
        assert_eq!(
            parse_sub_super("H~2~O and 2^10^"),
            vec![
                SubSuperToken::Text("H"),
                SubSuperToken::Subscript(Cow::Borrowed("2")),
                SubSuperToken::Text("O and 2"),
                SubSuperToken::Superscript(Cow::Borrowed("10")),
            ]
        );
    }

    #[test]
    fn test_escaped_spaces() {
        assert_eq!(
            parse_sub_super("P~a\\ b~ and x^a\\ b^"),
            vec![
                SubSuperToken::Text("P"),
                SubSuperToken::Subscript(Cow::Owned("a b".to_string())),
                SubSuperToken::Text(" and x"),
                SubSuperToken::Superscript(Cow::Owned("a b".to_string())),
            ]
        );
    }

    #[test]
    fn test_unescaped_spaces_not_parsed() {
        assert_eq!(
            parse_sub_super("P~a b~ and 2^a b^"),
            vec![SubSuperToken::Text("P~a b~ and 2^a b^")]
        );
    }

    #[test]
    fn test_leading_trailing_spaces() {
        assert_eq!(
            parse_sub_super("2^ 10^ and 2^10 ^"),
            vec![SubSuperToken::Text("2^ 10^ and 2^10 ^")]
        );
    }

    #[test]
    fn test_empty_delims() {
        assert_eq!(
            parse_sub_super("2^^3 and H~~O"),
            vec![SubSuperToken::Text("2^^3 and H~~O")]
        );
    }
}
