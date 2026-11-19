use wdconv_ir::CitationMode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCitation<'a> {
    pub key: &'a str,
    pub prefix: &'a str,
    pub suffix: &'a str,
    pub locator: &'a str,
    pub mode: CitationMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextOrCite<'a> {
    Text(&'a str),
    Cluster(Vec<ParsedCitation<'a>>),
}

/// Check if a character is valid in a citation key (after the first char).
/// Pandoc grammar: `[A-Za-z0-9_][A-Za-z0-9_:.#$%&+?<>~/-]*`
pub fn is_citation_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '_' | ':' | '.' | '#' | '$' | '%' | '&' | '+' | '?' | '<' | '>' | '~' | '/' | '-'
        )
}

/// Check if a character can start a citation key: ASCII alphanumeric or `_`.
pub fn is_citation_key_start(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Strip trailing punctuation characters from a key if they shouldn't end the key.
pub fn clean_key(key: &str) -> (&str, &str) {
    let mut end = key.len();
    while end > 0 {
        let last_char = key[..end].chars().next_back().unwrap();
        if matches!(
            last_char,
            ':' | '.' | '#' | '$' | '%' | '&' | '+' | '?' | '<' | '>' | '~' | '/' | '-'
        ) {
            end -= last_char.len_utf8();
        } else {
            break;
        }
    }
    (&key[..end], &key[end..])
}

/// Parse Pandoc citations in a text run.
pub fn parse_citations<'a>(src: &'a str) -> Vec<TextOrCite<'a>> {
    if !src.contains('@') {
        return vec![TextOrCite::Text(src)];
    }

    let mut result = Vec::new();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut text_start = 0;

    while i < len {
        // 1. Check for bracketed citation `[...]`
        if bytes[i] == b'[' && !is_escaped(bytes, i) {
            if let Some(close_idx) = find_matching_bracket(src, i) {
                let inside = &src[i + 1..close_idx];
                if let Some(cites) = parse_bracketed_cluster(inside) {
                    if i > text_start {
                        result.push(TextOrCite::Text(&src[text_start..i]));
                    }
                    result.push(TextOrCite::Cluster(cites));
                    i = close_idx + 1;
                    text_start = i;
                    continue;
                }
            }
        }

        // 2. Check for in-text citation `@key`
        if bytes[i] == b'@' && !is_escaped(bytes, i) {
            // Negative lookback: preceding char must not be alphanumeric, backslash, or '@'
            let prev_ok = if i == 0 {
                true
            } else {
                let prev_c = src[..i].chars().next_back().unwrap();
                !prev_c.is_ascii_alphanumeric() && prev_c != '\\' && prev_c != '@'
            };

            if prev_ok && i + 1 < len {
                let next_char = src[i + 1..].chars().next().unwrap();
                if is_citation_key_start(next_char) {
                    let key_start = i + 1;
                    let mut key_end = key_start;
                    for (k, c) in src[key_start..].char_indices() {
                        if is_citation_key_char(c) {
                            key_end = key_start + k + c.len_utf8();
                        } else {
                            break;
                        }
                    }

                    let raw_key = &src[key_start..key_end];
                    let (key, _trailing) = clean_key(raw_key);

                    if !key.is_empty() {
                        let actual_end = key_start + key.len();

                        // Lookahead: is `@key` followed by `[...]`?
                        let after_key = &src[actual_end..];
                        let mut consumed_end = actual_end;
                        let mut cites = Vec::new();

                        let trimmed_after = after_key.trim_start();
                        let whitespace_count = after_key.len() - trimmed_after.len();

                        if trimmed_after.starts_with('[') && !trimmed_after.starts_with("[^") {
                            let bracket_start_in_src = actual_end + whitespace_count;
                            if let Some(close_idx) =
                                find_matching_bracket(src, bracket_start_in_src)
                            {
                                let inside = &src[bracket_start_in_src + 1..close_idx];

                                // Inside brackets: e.g. `[p. 30]` or `[p. 30; -@smith04, p. 5]` or `[@smith04]`
                                let parts: Vec<&'a str> = inside.split(';').collect();
                                if let Some(first_part) = parts.first() {
                                    if first_part.contains('@') {
                                        cites.push(ParsedCitation {
                                            key,
                                            prefix: "",
                                            suffix: "",
                                            locator: "",
                                            mode: CitationMode::AuthorOnly,
                                        });
                                        if let Some(c) = parse_bracketed_part(first_part) {
                                            cites.push(c);
                                        }
                                    } else {
                                        let trimmed_first = first_part.trim();
                                        let loc =
                                            trimmed_first.trim_start_matches([',', ' ']).trim();
                                        cites.push(ParsedCitation {
                                            key,
                                            prefix: "",
                                            suffix: trimmed_first,
                                            locator: loc,
                                            mode: CitationMode::AuthorOnly,
                                        });
                                    }

                                    for part in &parts[1..] {
                                        if let Some(c) = parse_bracketed_part(part) {
                                            cites.push(c);
                                        }
                                    }
                                    consumed_end = close_idx + 1;
                                }
                            }
                        }

                        if cites.is_empty() {
                            // Standalone in-text citation
                            cites.push(ParsedCitation {
                                key,
                                prefix: "",
                                suffix: "",
                                locator: "",
                                mode: CitationMode::AuthorOnly,
                            });
                        }

                        if i > text_start {
                            result.push(TextOrCite::Text(&src[text_start..i]));
                        }
                        result.push(TextOrCite::Cluster(cites));
                        i = consumed_end;
                        text_start = i;
                        continue;
                    }
                }
            }
        }

        i += 1;
    }

    if text_start < len {
        result.push(TextOrCite::Text(&src[text_start..]));
    }

    result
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

fn find_matching_bracket(src: &str, start_idx: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut depth = 0;
    let mut i = start_idx;
    // Citations are short inline elements. Bound max search length and bracket nesting depth
    // to avoid quadratic scans on hostile/deep inputs.
    let max_search = (start_idx + 1024).min(len);

    while i < max_search {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            depth += 1;
            if depth > 4 {
                return None;
            }
        } else if bytes[i] == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_bracketed_part<'a>(part: &'a str) -> Option<ParsedCitation<'a>> {
    let p_bytes = part.as_bytes();
    let mut at_pos = None;

    for (idx, b) in p_bytes.iter().enumerate() {
        if *b == b'@' && !is_escaped(p_bytes, idx) {
            let prev_ok = if idx == 0 {
                true
            } else {
                let prev_c = part[..idx].chars().next_back().unwrap();
                !prev_c.is_ascii_alphanumeric() && prev_c != '@'
            };

            if prev_ok && idx + 1 < part.len() {
                let next_c = part[idx + 1..].chars().next().unwrap();
                if is_citation_key_start(next_c) {
                    at_pos = Some(idx);
                    break;
                }
            }
        }
    }

    let at_idx = at_pos?;

    // Determine if suppress author `-@`
    let (mode, prefix_end) =
        if at_idx > 0 && p_bytes[at_idx - 1] == b'-' && !is_escaped(p_bytes, at_idx - 1) {
            (CitationMode::SuppressAuthor, at_idx - 1)
        } else {
            (CitationMode::Normal, at_idx)
        };

    let raw_prefix = &part[..prefix_end];
    let prefix = raw_prefix.trim();

    // Extract key
    let key_start = at_idx + 1;
    let mut key_end = key_start;
    for (k, c) in part[key_start..].char_indices() {
        if is_citation_key_char(c) {
            key_end = key_start + k + c.len_utf8();
        } else {
            break;
        }
    }

    let raw_key = &part[key_start..key_end];
    let (key, _trailing) = clean_key(raw_key);
    if key.is_empty() {
        return None;
    }

    let raw_suffix = &part[key_start + key.len()..];
    let suffix = raw_suffix.trim_end();
    let locator = suffix.trim_start_matches([',', ' ']).trim();

    Some(ParsedCitation {
        key,
        prefix,
        suffix,
        locator,
        mode,
    })
}

/// Parse content inside brackets `...` into a list of `ParsedCitation`s.
/// Returns `None` if no valid citation exists inside the brackets.
fn parse_bracketed_cluster<'a>(inside: &'a str) -> Option<Vec<ParsedCitation<'a>>> {
    let parts: Vec<&'a str> = inside.split(';').collect();
    let mut cites = Vec::new();
    for part in parts {
        cites.push(parse_bracketed_part(part)?);
    }
    if cites.is_empty() { None } else { Some(cites) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_bracketed_simple() {
        let res = parse_citations("[@knuth84]");
        assert_eq!(
            res,
            vec![TextOrCite::Cluster(vec![ParsedCitation {
                key: "knuth84",
                prefix: "",
                suffix: "",
                locator: "",
                mode: CitationMode::Normal,
            }])]
        );
    }

    #[test]
    fn test_parse_bracketed_with_locator_and_multiple() {
        let res = parse_citations("[@knuth84, pp. 33-35; @lamport94]");
        assert_eq!(
            res,
            vec![TextOrCite::Cluster(vec![
                ParsedCitation {
                    key: "knuth84",
                    prefix: "",
                    suffix: ", pp. 33-35",
                    locator: "pp. 33-35",
                    mode: CitationMode::Normal,
                },
                ParsedCitation {
                    key: "lamport94",
                    prefix: "",
                    suffix: "",
                    locator: "",
                    mode: CitationMode::Normal,
                }
            ])]
        );
    }

    #[test]
    fn test_parse_prefix_and_suppress_author() {
        let res = parse_citations("[see -@knuth84, p. 10]");
        assert_eq!(
            res,
            vec![TextOrCite::Cluster(vec![ParsedCitation {
                key: "knuth84",
                prefix: "see",
                suffix: ", p. 10",
                locator: "p. 10",
                mode: CitationMode::SuppressAuthor,
            }])]
        );
    }

    #[test]
    fn test_parse_in_text() {
        let res = parse_citations("As @knuth84 [p. 10] says");
        assert_eq!(
            res,
            vec![
                TextOrCite::Text("As "),
                TextOrCite::Cluster(vec![ParsedCitation {
                    key: "knuth84",
                    prefix: "",
                    suffix: "p. 10",
                    locator: "p. 10",
                    mode: CitationMode::AuthorOnly,
                }]),
                TextOrCite::Text(" says"),
            ]
        );
    }

    #[test]
    fn test_parse_standalone_in_text() {
        let res = parse_citations("See @knuth84 for details.");
        assert_eq!(
            res,
            vec![
                TextOrCite::Text("See "),
                TextOrCite::Cluster(vec![ParsedCitation {
                    key: "knuth84",
                    prefix: "",
                    suffix: "",
                    locator: "",
                    mode: CitationMode::AuthorOnly,
                }]),
                TextOrCite::Text(" for details."),
            ]
        );
    }

    #[test]
    fn test_negative_cases() {
        assert_eq!(
            parse_citations("user@example.com"),
            vec![TextOrCite::Text("user@example.com")]
        );
        assert_eq!(
            parse_citations("\\@notacite"),
            vec![TextOrCite::Text("\\@notacite")]
        );
        assert_eq!(
            parse_citations("hello @ notacite"),
            vec![TextOrCite::Text("hello @ notacite")]
        );
        assert_eq!(
            parse_citations("[just brackets without cite]"),
            vec![TextOrCite::Text("[just brackets without cite]")]
        );
    }
}
