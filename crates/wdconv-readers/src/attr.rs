use bumpalo::Bump;
use wdconv_ir::{Attr, make_attr};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedAttr<'a> {
    pub id: Option<&'a str>,
    pub classes: Vec<&'a str>,
    pub kvs: Vec<(&'a str, &'a str)>,
}

impl<'a> ParsedAttr<'a> {
    pub fn is_empty(&self) -> bool {
        self.id.is_none() && self.classes.is_empty() && self.kvs.is_empty()
    }

    pub fn to_ir_attr(&self, arena: &'a Bump) -> Attr<'a> {
        if self.is_empty() {
            return None;
        }
        make_attr(arena, self.id.unwrap_or(""), &self.classes, &self.kvs)
    }
}

/// Try to parse an attribute block `{#id .class key="val"}` starting at the beginning of `src`.
/// Returns the parsed attributes and the total number of bytes consumed (including `{` and `}`).
pub fn parse_attr_block<'a>(src: &'a str) -> Option<(ParsedAttr<'a>, usize)> {
    let trimmed = src.trim_start();
    let lead_spaces = src.len() - trimmed.len();
    if !trimmed.starts_with('{') {
        return None;
    }

    // Find closing brace '}' taking quotes into account
    let mut in_quote: Option<char> = None;
    let mut end_idx = None;
    let mut escaped = false;

    for (i, c) in trimmed.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = in_quote {
            if c == q {
                in_quote = None;
            }
        } else if c == '"' || c == '\'' {
            in_quote = Some(c);
        } else if c == '}' {
            end_idx = Some(i);
            break;
        }
    }

    let end_idx = end_idx?;
    let content = &trimmed[1..end_idx];

    let mut parsed = ParsedAttr::default();
    let mut chars = content.char_indices().peekable();

    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }

        // Token start
        let mut token_end = content.len();
        let mut quote: Option<char> = None;
        let mut token_escaped = false;

        while let Some(&(i, ch)) = chars.peek() {
            if token_escaped {
                token_escaped = false;
                chars.next();
                continue;
            }
            if ch == '\\' {
                token_escaped = true;
                chars.next();
                continue;
            }
            if let Some(q) = quote {
                if ch == q {
                    quote = None;
                }
                chars.next();
            } else if ch == '"' || ch == '\'' {
                quote = Some(ch);
                chars.next();
            } else if ch.is_whitespace() {
                token_end = i;
                break;
            } else {
                chars.next();
            }
        }

        let token = &content[start..token_end];
        if token.is_empty() {
            continue;
        }

        if let Some(id) = token.strip_prefix('#') {
            parsed.id = Some(id);
        } else if let Some(class) = token.strip_prefix('.') {
            parsed.classes.push(class);
        } else if let Some((k, v)) = token.split_once('=') {
            let v_clean = if (v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\''))
            {
                if v.len() >= 2 { &v[1..v.len() - 1] } else { v }
            } else {
                v
            };
            parsed.kvs.push((k, v_clean));
        } else {
            // Not a valid Pandoc attribute item (bare word without #, ., or =)
            return None;
        }
    }

    if parsed.is_empty() {
        return None;
    }

    let total_consumed = lead_spaces + end_idx + 1;
    Some((parsed, total_consumed))
}

/// Extract language and attribute block from fenced code info string.
/// E.g. `rust {#lst:example .numberLines}` -> ("rust", Some(attr))
/// E.g. `{.python #lst:py}` -> ("python", Some(attr))
pub fn parse_code_info<'a>(info: &'a str) -> (&'a str, ParsedAttr<'a>) {
    let trimmed = info.trim();
    if trimmed.is_empty() {
        return ("", ParsedAttr::default());
    }

    if let Some(brace_pos) = trimmed.find('{') {
        let before_brace = trimmed[..brace_pos].trim();
        if let Some((attr, _)) = parse_attr_block(&trimmed[brace_pos..]) {
            let lang = if !before_brace.is_empty() {
                before_brace
            } else {
                attr.classes.first().copied().unwrap_or_default()
            };
            return (lang, attr);
        }
    }

    // Bare info string without braces
    let mut parts = trimmed.split_whitespace();
    let lang = parts.next().unwrap_or("");
    (lang, ParsedAttr::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_attributes() {
        let (attr, len) = parse_attr_block("{#fig:test .wide width=50%} rest").unwrap();
        assert_eq!(attr.id, Some("fig:test"));
        assert_eq!(attr.classes, vec!["wide"]);
        assert_eq!(attr.kvs, vec![("width", "50%")]);
        assert_eq!(len, 27);

        let (attr2, _) = parse_attr_block("{#myid .c1 .c2 key=\"val with spaces\"}").unwrap();
        assert_eq!(attr2.id, Some("myid"));
        assert_eq!(attr2.classes, vec!["c1", "c2"]);
        assert_eq!(attr2.kvs, vec![("key", "val with spaces")]);

        let (attr3, _) = parse_attr_block("{.highlight title='Single Quote'}").unwrap();
        assert_eq!(attr3.classes, vec!["highlight"]);
        assert_eq!(attr3.kvs, vec![("title", "Single Quote")]);

        assert!(parse_attr_block("not braces").is_none());
        assert!(parse_attr_block("{unclosed").is_none());
    }

    #[test]
    fn test_parse_code_info() {
        let (lang, attr) = parse_code_info("rust {#lst:main .numberLines}");
        assert_eq!(lang, "rust");
        assert_eq!(attr.id, Some("lst:main"));
        assert_eq!(attr.classes, vec!["numberLines"]);

        let (lang2, attr2) = parse_code_info("{.python #py1}");
        assert_eq!(lang2, "python");
        assert_eq!(attr2.id, Some("py1"));

        let (lang3, _) = parse_code_info("cpp");
        assert_eq!(lang3, "cpp");
    }
}
