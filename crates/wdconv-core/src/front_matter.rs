//! Robust YAML (`---`) and TOML (`+++`) front matter parser with precise line diagnostics,
//! full Unicode support, nested structures, and chapter metadata precedence helpers.

use std::collections::BTreeMap;
use std::fmt;

/// An owned front-matter value supporting strings, booleans, numbers, lists, and maps.
#[derive(Debug, Clone, PartialEq)]
pub enum FrontMatterValue {
    String(String),
    Bool(bool),
    Number(String),
    List(Vec<FrontMatterValue>),
    Map(BTreeMap<String, FrontMatterValue>),
}

impl FrontMatterValue {
    /// If this value is a string, returns borrowed slice.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// If this value is a boolean, returns it.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// If this value is a list, returns slice.
    #[must_use]
    pub fn as_list(&self) -> Option<&[FrontMatterValue]> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }

    /// If this value is a map, returns map reference.
    #[must_use]
    pub fn as_map(&self) -> Option<&BTreeMap<String, FrontMatterValue>> {
        match self {
            Self::Map(m) => Some(m),
            _ => None,
        }
    }
}

/// Structured front matter extracted from a document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrontMatter {
    /// Explicit chapter title if set in front matter.
    pub title: Option<String>,
    /// Explicit language code if set in front matter (`lang` or `language`).
    pub language: Option<String>,
    /// All key-value pairs (including title, language, and custom nested metadata).
    pub fields: BTreeMap<String, FrontMatterValue>,
}

/// An error encountered while parsing front matter, with 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatterError {
    /// 1-based line number within the entire document.
    pub line: usize,
    /// 1-based column number (character offset in line).
    pub col: usize,
    /// Human-readable explanation.
    pub message: String,
}

impl fmt::Display for FrontMatterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "front matter error at line {}, column {}: {}",
            self.line, self.col, self.message
        )
    }
}

impl std::error::Error for FrontMatterError {}

/// Result of splitting front matter from document content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontMatterKind {
    Yaml,
    Toml,
}

/// Splits optional front matter (`---` or `+++`) from the document body.
/// Returns `Ok(Some((kind, raw_content, body_slice, start_line)))` if valid fences exist,
/// `Ok(None)` if no front matter opening fence exists, or `Err(FrontMatterError)` if opening
/// fence exists but closing fence is missing.
pub fn split_front_matter(
    src: &str,
) -> Result<Option<(FrontMatterKind, &str, &str, usize)>, FrontMatterError> {
    let clean_src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let (kind, fence) =
        if clean_src.starts_with("---\n") || clean_src.starts_with("---\r\n") || clean_src == "---"
        {
            (FrontMatterKind::Yaml, "---")
        } else if clean_src.starts_with("+++\n")
            || clean_src.starts_with("+++\r\n")
            || clean_src == "+++"
        {
            (FrontMatterKind::Toml, "+++")
        } else {
            return Ok(None);
        };

    let fence_len = if clean_src.starts_with(&format!("{fence}\r\n")) {
        5
    } else {
        4
    };

    let rest = &clean_src[fence_len..];
    let mut current_offset = 0;

    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed == fence || (kind == FrontMatterKind::Yaml && trimmed == "...") {
            let content = &rest[..current_offset];
            // Remove trailing newline before the fence
            let content_trimmed = content
                .strip_suffix("\r\n")
                .or_else(|| content.strip_suffix('\n'))
                .unwrap_or(content);
            let body_start = fence_len + current_offset + line.len();
            let body = &clean_src[body_start..];
            return Ok(Some((kind, content_trimmed, body, 2)));
        }
        current_offset += line.len();
    }

    Err(FrontMatterError {
        line: 1,
        col: 1,
        message: format!("unclosed front matter fence `{fence}`"),
    })
}

/// Parses front matter from the input document. Returns the parsed [`FrontMatter`] and body slice.
pub fn parse_front_matter(src: &str) -> Result<(Option<FrontMatter>, &str), FrontMatterError> {
    match split_front_matter(src)? {
        None => Ok((None, src)),
        Some((kind, raw, body, start_line)) => {
            let fm = match kind {
                FrontMatterKind::Yaml => parse_yaml_front_matter(raw, start_line)?,
                FrontMatterKind::Toml => parse_toml_front_matter(raw, start_line)?,
            };
            Ok((Some(fm), body))
        }
    }
}

// ---------------------------------------------------------------------------
// YAML Front Matter Parser
// ---------------------------------------------------------------------------

struct YamlParser<'a> {
    lines: Vec<&'a str>,
    start_line: usize,
    idx: usize,
}

impl<'a> YamlParser<'a> {
    fn new(raw: &'a str, start_line: usize) -> Self {
        YamlParser {
            lines: raw.split('\n').map(|l| l.trim_end_matches('\r')).collect(),
            start_line,
            idx: 0,
        }
    }

    fn current_line_num(&self) -> usize {
        self.start_line + self.idx
    }

    fn parse_map(
        &mut self,
        base_indent: usize,
    ) -> Result<BTreeMap<String, FrontMatterValue>, FrontMatterError> {
        let mut map = BTreeMap::new();

        while self.idx < self.lines.len() {
            let line = self.lines[self.idx];
            let trimmed = line.trim();

            if trimmed.is_empty() || trimmed.starts_with('#') {
                self.idx += 1;
                continue;
            }

            let indent = line.len() - line.trim_start().len();
            if indent < base_indent {
                break;
            }
            if indent > base_indent {
                return Err(FrontMatterError {
                    line: self.current_line_num(),
                    col: indent + 1,
                    message: format!(
                        "unexpected indentation: expected {base_indent}, found {indent}"
                    ),
                });
            }

            let line_stripped = line.trim_start();
            let colon_idx = find_colon(line_stripped).ok_or_else(|| FrontMatterError {
                line: self.current_line_num(),
                col: indent + 1,
                message: "expected `key: value` mapping".into(),
            })?;

            let raw_key = line_stripped[..colon_idx].trim();
            let key = parse_scalar_string(raw_key).map_err(|msg| FrontMatterError {
                line: self.current_line_num(),
                col: indent + 1,
                message: msg,
            })?;

            if key.is_empty() {
                return Err(FrontMatterError {
                    line: self.current_line_num(),
                    col: indent + 1,
                    message: "key cannot be empty".into(),
                });
            }

            let raw_val = line_stripped[colon_idx + 1..].trim();
            self.idx += 1;

            let val = if raw_val.is_empty() {
                // Peek ahead for nested list or map
                if let Some(next_indent) = self.peek_indent() {
                    if next_indent > base_indent {
                        let next_line = self.lines[self.idx].trim_start();
                        if next_line.starts_with("- ") || next_line == "-" {
                            FrontMatterValue::List(self.parse_list(next_indent)?)
                        } else {
                            FrontMatterValue::Map(self.parse_map(next_indent)?)
                        }
                    } else {
                        FrontMatterValue::String(String::new())
                    }
                } else {
                    FrontMatterValue::String(String::new())
                }
            } else {
                parse_yaml_value(raw_val, self.current_line_num() - 1)?
            };

            map.insert(key, val);
        }

        Ok(map)
    }

    fn parse_list(
        &mut self,
        base_indent: usize,
    ) -> Result<Vec<FrontMatterValue>, FrontMatterError> {
        let mut list = Vec::new();

        while self.idx < self.lines.len() {
            let line = self.lines[self.idx];
            let trimmed = line.trim();

            if trimmed.is_empty() || trimmed.starts_with('#') {
                self.idx += 1;
                continue;
            }

            let indent = line.len() - line.trim_start().len();
            if indent < base_indent {
                break;
            }
            if indent > base_indent {
                return Err(FrontMatterError {
                    line: self.current_line_num(),
                    col: indent + 1,
                    message: format!(
                        "unexpected list indentation: expected {base_indent}, found {indent}"
                    ),
                });
            }

            let line_stripped = line.trim_start();
            if !line_stripped.starts_with('-') {
                break;
            }

            let after_dash = if let Some(stripped) = line_stripped.strip_prefix("- ") {
                stripped
            } else if line_stripped == "-" {
                ""
            } else {
                break;
            };

            let item_val = after_dash.trim();
            self.idx += 1;

            if item_val.is_empty() {
                if let Some(next_indent) = self.peek_indent() {
                    if next_indent > base_indent {
                        let next_line = self.lines[self.idx].trim_start();
                        if next_line.starts_with("- ") || next_line == "-" {
                            list.push(FrontMatterValue::List(self.parse_list(next_indent)?));
                        } else {
                            list.push(FrontMatterValue::Map(self.parse_map(next_indent)?));
                        }
                    } else {
                        list.push(FrontMatterValue::String(String::new()));
                    }
                } else {
                    list.push(FrontMatterValue::String(String::new()));
                }
            } else {
                list.push(parse_yaml_value(item_val, self.current_line_num() - 1)?);
            }
        }

        Ok(list)
    }

    fn peek_indent(&self) -> Option<usize> {
        let mut i = self.idx;
        while i < self.lines.len() {
            let l = self.lines[i];
            let t = l.trim();
            if !t.is_empty() && !t.starts_with('#') {
                return Some(l.len() - l.trim_start().len());
            }
            i += 1;
        }
        None
    }
}

fn find_colon(s: &str) -> Option<usize> {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && in_double {
            escaped = true;
            continue;
        }
        if c == '\'' && !in_double {
            in_single = !in_single;
        } else if c == '"' && !in_single {
            in_double = !in_double;
        } else if c == ':' && !in_single && !in_double {
            return Some(i);
        }
    }
    None
}

fn parse_yaml_value(raw: &str, line_num: usize) -> Result<FrontMatterValue, FrontMatterError> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(FrontMatterValue::String(String::new()));
    }

    // Flow list: [a, b, c]
    if s.starts_with('[') && s.ends_with(']') {
        return parse_flow_list(&s[1..s.len() - 1], line_num);
    }

    // Flow map: {k: v}
    if s.starts_with('{') && s.ends_with('}') {
        return parse_flow_map(&s[1..s.len() - 1], line_num);
    }

    // Boolean
    match s.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => return Ok(FrontMatterValue::Bool(true)),
        "false" | "no" | "off" => return Ok(FrontMatterValue::Bool(false)),
        _ => {}
    }

    // Number
    if let Ok(_n) = s.parse::<i64>() {
        return Ok(FrontMatterValue::Number(s.to_string()));
    }
    if let Ok(_f) = s.parse::<f64>() {
        return Ok(FrontMatterValue::Number(s.to_string()));
    }

    // String (quoted or unquoted)
    let parsed_str = parse_scalar_string(s).map_err(|msg| FrontMatterError {
        line: line_num,
        col: 1,
        message: msg,
    })?;
    Ok(FrontMatterValue::String(parsed_str))
}

fn parse_flow_list(inner: &str, line_num: usize) -> Result<FrontMatterValue, FrontMatterError> {
    let mut items = Vec::new();
    let parts = split_flow(inner);
    for p in parts {
        let p_trim = p.trim();
        if !p_trim.is_empty() {
            items.push(parse_yaml_value(p_trim, line_num)?);
        }
    }
    Ok(FrontMatterValue::List(items))
}

fn parse_flow_map(inner: &str, line_num: usize) -> Result<FrontMatterValue, FrontMatterError> {
    let mut map = BTreeMap::new();
    let parts = split_flow(inner);
    for p in parts {
        let p_trim = p.trim();
        if p_trim.is_empty() {
            continue;
        }
        let colon = find_colon(p_trim).ok_or_else(|| FrontMatterError {
            line: line_num,
            col: 1,
            message: "expected `key: value` in inline map".into(),
        })?;
        let k = parse_scalar_string(p_trim[..colon].trim()).map_err(|msg| FrontMatterError {
            line: line_num,
            col: 1,
            message: msg,
        })?;
        let v = parse_yaml_value(p_trim[colon + 1..].trim(), line_num)?;
        map.insert(k, v);
    }
    Ok(FrontMatterValue::Map(map))
}

fn split_flow(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth_bracket = 0;
    let mut depth_brace = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut start = 0;

    for (i, c) in s.char_indices() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '[' if !in_single && !in_double => depth_bracket += 1,
            ']' if !in_single && !in_double && depth_bracket > 0 => depth_bracket -= 1,
            '{' if !in_single && !in_double => depth_brace += 1,
            '}' if !in_single && !in_double && depth_brace > 0 => depth_brace -= 1,
            ',' if !in_single && !in_double && depth_bracket == 0 && depth_brace == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < s.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn parse_scalar_string(s: &str) -> Result<String, String> {
    if s.starts_with('\'') {
        if s.len() >= 2 && s.ends_with('\'') {
            return Ok(s[1..s.len() - 1].replace("''", "'"));
        }
        return Err("unclosed single-quoted string".into());
    }
    if s.starts_with('"') {
        if s.len() >= 2 && s.ends_with('"') {
            return unescape_double_quoted(&s[1..s.len() - 1]);
        }
        return Err("unclosed double-quoted string".into());
    }
    Ok(s.to_string())
}

fn unescape_double_quoted(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();

    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if hex.len() != 4 {
                        return Err("invalid unicode escape `\\u`".into());
                    }
                    let code = u32::from_str_radix(&hex, 16)
                        .map_err(|_| "invalid hex in unicode escape".to_string())?;
                    let ch = char::from_u32(code)
                        .ok_or_else(|| "invalid unicode code point".to_string())?;
                    out.push(ch);
                }
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => return Err("dangling escape backslash".into()),
            }
        } else {
            out.push(c);
        }
    }

    Ok(out)
}

fn parse_yaml_front_matter(raw: &str, start_line: usize) -> Result<FrontMatter, FrontMatterError> {
    let mut parser = YamlParser::new(raw, start_line);
    let map = parser.parse_map(0)?;

    let title = map
        .get("title")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let language = map
        .get("lang")
        .or_else(|| map.get("language"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    Ok(FrontMatter {
        title,
        language,
        fields: map,
    })
}

// ---------------------------------------------------------------------------
// TOML Front Matter Parser
// ---------------------------------------------------------------------------

fn parse_toml_front_matter(raw: &str, start_line: usize) -> Result<FrontMatter, FrontMatterError> {
    let mut root_map = BTreeMap::new();
    let mut current_section: Option<Vec<String>> = None;

    for (idx, line) in raw.split('\n').enumerate() {
        let line_num = start_line + idx;
        let trimmed = line.trim_end_matches('\r').trim();

        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        // Section header: [section] or [section.subsection]
        if trimmed.starts_with('[') && trimmed.ends_with(']') && !trimmed.starts_with("[[") {
            let section_path = &trimmed[1..trimmed.len() - 1];
            let parts: Vec<String> = section_path
                .split('.')
                .map(|p| p.trim().to_string())
                .collect();
            if parts.iter().any(String::is_empty) {
                return Err(FrontMatterError {
                    line: line_num,
                    col: 1,
                    message: format!("invalid table header `{trimmed}`"),
                });
            }
            current_section = Some(parts);
            continue;
        }

        // Key = Value
        let eq_idx = match trimmed.find('=') {
            Some(i) => i,
            None => {
                return Err(FrontMatterError {
                    line: line_num,
                    col: 1,
                    message: "expected `key = value` in TOML".into(),
                });
            }
        };

        let raw_key = trimmed[..eq_idx].trim();
        let key = parse_scalar_string(raw_key).map_err(|msg| FrontMatterError {
            line: line_num,
            col: 1,
            message: msg,
        })?;

        if key.is_empty() {
            return Err(FrontMatterError {
                line: line_num,
                col: 1,
                message: "key cannot be empty".into(),
            });
        }

        let raw_val = trimmed[eq_idx + 1..].trim();
        let val = parse_yaml_value(raw_val, line_num)?;

        if let Some(ref sec_path) = current_section {
            insert_into_nested_map(&mut root_map, sec_path, key, val);
        } else {
            root_map.insert(key, val);
        }
    }

    let title = root_map
        .get("title")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let language = root_map
        .get("lang")
        .or_else(|| root_map.get("language"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    Ok(FrontMatter {
        title,
        language,
        fields: root_map,
    })
}

fn insert_into_nested_map(
    root: &mut BTreeMap<String, FrontMatterValue>,
    path: &[String],
    key: String,
    value: FrontMatterValue,
) {
    if path.is_empty() {
        root.insert(key, value);
        return;
    }

    let mut current = root;
    for part in path {
        let entry = current
            .entry(part.clone())
            .or_insert_with(|| FrontMatterValue::Map(BTreeMap::new()));
        if let FrontMatterValue::Map(next_map) = entry {
            current = next_map;
        } else {
            return;
        }
    }
    current.insert(key, value);
}

// ---------------------------------------------------------------------------
// Precedence Helpers
// ---------------------------------------------------------------------------

/// Resolves chapter title according to strict Architecture v2 precedence:
/// 1. Front-matter `title`
/// 2. First `# ` heading in chapter body
/// 3. Humanized file stem fallback
#[must_use]
pub fn resolve_chapter_title(
    front_matter_title: Option<&str>,
    first_h1_heading: Option<&str>,
    file_stem: &str,
) -> String {
    if let Some(t) = front_matter_title {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(h) = first_h1_heading {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    crate::text::humanize(file_stem)
}

/// Resolves chapter language according to precedence:
/// 1. Chapter front-matter `lang` or `language`
/// 2. Document/book default language
#[must_use]
pub fn resolve_chapter_language<'a>(
    chapter_front_matter_lang: Option<&'a str>,
    book_lang: &'a str,
) -> &'a str {
    chapter_front_matter_lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(book_lang)
}

/// Extracts the first level-1 heading `# Heading` from Markdown text outside code fences.
#[must_use]
pub fn extract_first_markdown_h1(src: &str) -> Option<&str> {
    let mut in_fence = false;
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence && trimmed.starts_with("# ") {
            let heading = trimmed[2..].trim();
            if !heading.is_empty() {
                return Some(heading);
            }
        }
    }
    None
}
