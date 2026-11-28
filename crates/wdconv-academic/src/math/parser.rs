//! Recursive-descent LaTeX math parser producing a typed MathNode tree (Spec 06 §3).

use super::ast::*;
use super::symbols::find_symbol;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MathParseError {
    #[error("unexpected end of LaTeX math input")]
    UnexpectedEof,
    #[error("unclosed group: expected '{expected}', found end of input")]
    UnclosedGroup { expected: char },
    #[error("unclosed environment: expected '\\end{{{expected}}}'")]
    UnclosedEnvironment { expected: String },
    #[error("unsupported LaTeX math command: '\\{0}'")]
    UnsupportedCommand(String),
}

pub fn parse_latex(source: &str) -> Result<MathNode, MathParseError> {
    let mut parser = Parser::new(source);
    let nodes = parser.parse_sequence(None)?;
    Ok(MathNode::Row(nodes).simplify())
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn skip_whitespace(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() {
                self.next();
            } else if c == '%' {
                // LaTeX comment until end of line
                while let Some(ch) = self.next() {
                    if ch == '\n' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.input[self.pos..].starts_with(prefix)
    }

    fn parse_sequence(&mut self, stop_char: Option<char>) -> Result<Vec<MathNode>, MathParseError> {
        let mut nodes = Vec::new();

        loop {
            self.skip_whitespace();
            let c = match self.peek() {
                Some(c) => c,
                None => {
                    if let Some(expected) = stop_char {
                        return Err(MathParseError::UnclosedGroup { expected });
                    }
                    break;
                }
            };

            if let Some(stop) = stop_char {
                if c == stop {
                    self.next();
                    break;
                }
            }

            // Check for \end{...} or \right or & or \\ when inside sub-structures
            if c == '\\' && (self.starts_with("\\end{") || self.starts_with("\\right")) {
                break;
            }
            if c == '&' || self.starts_with("\\\\") {
                break;
            }

            let node = self.parse_atom()?;
            let node = self.parse_postscripts(node)?;
            nodes.push(node);
        }

        Ok(nodes)
    }

    fn parse_atom(&mut self) -> Result<MathNode, MathParseError> {
        self.skip_whitespace();
        let c = self.peek().ok_or(MathParseError::UnexpectedEof)?;

        if c == '{' {
            self.next();
            let nodes = self.parse_sequence(Some('}'))?;
            return Ok(MathNode::Row(nodes).simplify());
        }

        if c == '\\' {
            return self.parse_command();
        }

        if c.is_ascii_digit() {
            return Ok(self.parse_number());
        }

        if c.is_alphabetic() {
            self.next();
            return Ok(MathNode::Ident(c.to_string()));
        }

        // Single punctuation or operator
        self.next();
        match c {
            '+' | '-' | '*' | '/' | '=' | '<' | '>' | '!' | '?' | ':' => {
                Ok(MathNode::Op(c.to_string()))
            }
            ',' | ';' => Ok(MathNode::Op(c.to_string())),
            '(' | ')' | '[' | ']' => Ok(MathNode::Op(c.to_string())),
            '|' => Ok(MathNode::Op("|".to_string())),
            '~' => Ok(MathNode::Space(MathSpace::Medium)),
            other => Ok(MathNode::Ident(other.to_string())),
        }
    }

    fn parse_number(&mut self) -> MathNode {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit()
                || (c == '.'
                    && self.input[self.pos + 1..]
                        .chars()
                        .next()
                        .is_some_and(|n| n.is_ascii_digit()))
            {
                self.next();
            } else {
                break;
            }
        }
        MathNode::Number(self.input[start..self.pos].to_string())
    }

    fn parse_command(&mut self) -> Result<MathNode, MathParseError> {
        assert_eq!(self.next(), Some('\\'));

        // Handle special single-character commands: \{, \}, \%, \&, \_, \#, \$, \, \:, \;, \!, \\, \|
        if let Some(c) = self.peek() {
            match c {
                '{' | '}' => {
                    self.next();
                    return Ok(MathNode::Op(c.to_string()));
                }
                '|' => {
                    self.next();
                    return Ok(MathNode::Op("‖".to_string()));
                }
                '%' | '&' | '_' | '#' | '$' => {
                    self.next();
                    return Ok(MathNode::Ident(c.to_string()));
                }
                ',' => {
                    self.next();
                    return Ok(MathNode::Space(MathSpace::Thin));
                }
                ':' => {
                    self.next();
                    return Ok(MathNode::Space(MathSpace::Medium));
                }
                ';' => {
                    self.next();
                    return Ok(MathNode::Space(MathSpace::Thick));
                }
                '!' => {
                    self.next();
                    return Ok(MathNode::Space(MathSpace::Negative));
                }
                ' ' => {
                    self.next();
                    return Ok(MathNode::Space(MathSpace::Medium));
                }
                '\\' => {
                    self.next();
                    return Ok(MathNode::Op("\\\\".to_string()));
                }
                _ => {}
            }
        }

        // Read command name
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_alphabetic() {
                self.next();
            } else {
                break;
            }
        }
        let cmd = &self.input[start..self.pos];
        if cmd.is_empty() {
            return Err(MathParseError::UnexpectedEof);
        }

        match cmd {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let style = match cmd {
                    "dfrac" => FracStyle::Display,
                    "tfrac" => FracStyle::Text,
                    "cfrac" => FracStyle::Continued,
                    _ => FracStyle::Default,
                };
                let num = self.parse_arg()?;
                let den = self.parse_arg()?;
                Ok(MathNode::Frac {
                    num: Box::new(num),
                    den: Box::new(den),
                    style,
                })
            }
            "sqrt" => {
                let index = if self.peek() == Some('[') {
                    self.next();
                    let idx = self.parse_sequence(Some(']'))?;
                    Some(Box::new(MathNode::Row(idx).simplify()))
                } else {
                    None
                };
                let radicand = self.parse_arg()?;
                Ok(MathNode::Root {
                    index,
                    radicand: Box::new(radicand),
                })
            }
            "binom" => {
                let top = self.parse_arg()?;
                let bottom = self.parse_arg()?;
                Ok(MathNode::Binom {
                    top: Box::new(top),
                    bottom: Box::new(bottom),
                })
            }
            "left" => self.parse_delimited(),
            "begin" => self.parse_environment(),
            "mathbf" | "mathit" | "mathrm" | "mathbb" | "mathcal" | "mathsf" | "mathtt" | "bm" => {
                let style = match cmd {
                    "mathbf" => MathStyle::Bold,
                    "mathit" => MathStyle::Italic,
                    "mathrm" => MathStyle::Roman,
                    "mathbb" => MathStyle::Blackboard,
                    "mathcal" => MathStyle::Calligraphic,
                    "mathsf" => MathStyle::SansSerif,
                    "mathtt" => MathStyle::Typewriter,
                    "bm" => MathStyle::BoldMath,
                    _ => MathStyle::Roman,
                };
                let content = self.parse_arg()?;
                Ok(MathNode::Styled {
                    style,
                    content: Box::new(content),
                })
            }
            "text" | "operatorname" => {
                let text = self.parse_text_arg()?;
                Ok(MathNode::Text(text))
            }
            "pmod" => {
                let m = self.parse_arg()?;
                Ok(MathNode::Row(vec![
                    MathNode::Text(" (mod ".to_string()),
                    m,
                    MathNode::Text(")".to_string()),
                ]))
            }
            "hat" | "bar" | "tilde" | "vec" | "dot" | "ddot" | "overline" | "underline" => {
                let base = self.parse_arg()?;
                Ok(MathNode::Accent {
                    accent: cmd.to_string(),
                    base: Box::new(base),
                })
            }
            "quad" => Ok(MathNode::Space(MathSpace::Quad)),
            "qquad" => Ok(MathNode::Space(MathSpace::Qquad)),
            other => {
                if let Some(sym) = find_symbol(other) {
                    Ok(MathNode::Symbol {
                        latex: sym.latex.to_string(),
                        unicode: sym.unicode.to_string(),
                        typst: sym.typst.to_string(),
                        is_op: sym.is_op,
                    })
                } else {
                    // Unknown command: fallback to identifier
                    Ok(MathNode::Ident(format!("\\{other}")))
                }
            }
        }
    }

    fn parse_arg(&mut self) -> Result<MathNode, MathParseError> {
        self.skip_whitespace();
        let c = self.peek().ok_or(MathParseError::UnexpectedEof)?;
        if c == '{' {
            self.next();
            let nodes = self.parse_sequence(Some('}'))?;
            Ok(MathNode::Row(nodes).simplify())
        } else {
            self.parse_atom()
        }
    }

    fn parse_text_arg(&mut self) -> Result<String, MathParseError> {
        self.skip_whitespace();
        if self.peek() == Some('{') {
            self.next();
            let start = self.pos;
            let mut depth = 1;
            while let Some(c) = self.next() {
                if c == '{' {
                    depth += 1;
                } else if c == '}' {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(self.input[start..self.pos - 1].to_string());
                    }
                }
            }
            Err(MathParseError::UnclosedGroup { expected: '}' })
        } else {
            let atom = self.parse_atom()?;
            match atom {
                MathNode::Ident(s) | MathNode::Number(s) => Ok(s),
                _ => Ok(String::new()),
            }
        }
    }

    fn parse_delimited(&mut self) -> Result<MathNode, MathParseError> {
        self.skip_whitespace();
        let open_str = self.parse_delimiter_token()?;
        let content_nodes = self.parse_sequence(None)?;

        // Must find \right
        self.skip_whitespace();
        if !self.starts_with("\\right") {
            return Err(MathParseError::UnclosedGroup { expected: ')' });
        }
        self.pos += 6; // skip \right
        self.skip_whitespace();
        let close_str = self.parse_delimiter_token()?;

        Ok(MathNode::Delimited {
            open: open_str,
            close: close_str,
            content: Box::new(MathNode::Row(content_nodes).simplify()),
        })
    }

    fn parse_delimiter_token(&mut self) -> Result<String, MathParseError> {
        self.skip_whitespace();
        if self.starts_with("\\{") {
            self.pos += 2;
            Ok("{".to_string())
        } else if self.starts_with("\\}") {
            self.pos += 2;
            Ok("}".to_string())
        } else if self.starts_with("\\|") {
            self.pos += 2;
            Ok("‖".to_string())
        } else if self.starts_with("\\langle") {
            self.pos += 7;
            Ok("⟨".to_string())
        } else if self.starts_with("\\rangle") {
            self.pos += 7;
            Ok("⟩".to_string())
        } else if self.starts_with(".") {
            self.next();
            Ok("".to_string()) // null delimiter
        } else if let Some(c) = self.next() {
            Ok(c.to_string())
        } else {
            Err(MathParseError::UnexpectedEof)
        }
    }

    fn parse_environment(&mut self) -> Result<MathNode, MathParseError> {
        let env_name = self.parse_text_arg()?;
        let kind = match env_name.as_str() {
            "matrix" => MatrixKind::Matrix,
            "pmatrix" => MatrixKind::Pmatrix,
            "bmatrix" => MatrixKind::Bmatrix,
            "vmatrix" => MatrixKind::Vmatrix,
            "Vmatrix" => MatrixKind::Vvmatrix,
            "aligned" | "align" | "align*" => MatrixKind::Aligned,
            "cases" => MatrixKind::Cases,
            "array" => {
                // optionally skip col format like {cc}
                self.skip_whitespace();
                if self.peek() == Some('{') {
                    let _ = self.parse_text_arg();
                }
                MatrixKind::Array
            }
            other => {
                return Err(MathParseError::UnsupportedCommand(format!(
                    "begin{{{other}}}"
                )));
            }
        };

        let mut rows = Vec::new();
        let mut current_row = Vec::new();

        loop {
            self.skip_whitespace();
            if self.starts_with("\\end{") {
                self.pos += 4;
                let end_name = self.parse_text_arg()?;
                if end_name != env_name {
                    return Err(MathParseError::UnclosedEnvironment { expected: env_name });
                }
                if !current_row.is_empty() {
                    rows.push(current_row);
                }
                break;
            }

            let cell_nodes = self.parse_sequence(None)?;
            current_row.push(MathNode::Row(cell_nodes).simplify());

            self.skip_whitespace();
            if self.starts_with("&") {
                self.next(); // consume &
            } else if self.starts_with("\\\\") {
                self.pos += 2; // consume \\
                rows.push(std::mem::take(&mut current_row));
            } else if self.starts_with("\\end{") {
                // handled in next loop iteration
            } else if self.pos >= self.input.len() {
                return Err(MathParseError::UnclosedEnvironment { expected: env_name });
            }
        }

        Ok(MathNode::Matrix { kind, rows })
    }

    fn parse_postscripts(&mut self, base: MathNode) -> Result<MathNode, MathParseError> {
        let mut current = base;

        loop {
            self.skip_whitespace();
            let c = match self.peek() {
                Some(c) => c,
                None => break,
            };

            if c == '\'' {
                self.next();
                current = MathNode::Sup {
                    base: Box::new(current),
                    exp: Box::new(MathNode::Op("′".to_string())),
                };
                continue;
            }

            if c == '^' {
                self.next();
                let exp = self.parse_arg()?;
                // If current is already a Sub, combine into SubSup
                current = match current {
                    MathNode::Sub { base, sub } => MathNode::SubSup {
                        base,
                        sub,
                        exp: Box::new(exp),
                    },
                    MathNode::Symbol {
                        latex,
                        unicode,
                        typst,
                        is_op,
                    } if is_bigop(&latex) => MathNode::UnderOver {
                        op: Box::new(MathNode::Symbol {
                            latex,
                            unicode,
                            typst,
                            is_op,
                        }),
                        under: None,
                        over: Some(Box::new(exp)),
                    },
                    MathNode::UnderOver {
                        op,
                        under,
                        over: None,
                    } => MathNode::UnderOver {
                        op,
                        under,
                        over: Some(Box::new(exp)),
                    },
                    b => MathNode::Sup {
                        base: Box::new(b),
                        exp: Box::new(exp),
                    },
                };
                continue;
            }

            if c == '_' {
                self.next();
                let sub = self.parse_arg()?;
                // If current is already a Sup, combine into SubSup
                current = match current {
                    MathNode::Sup { base, exp } => MathNode::SubSup {
                        base,
                        sub: Box::new(sub),
                        exp,
                    },
                    MathNode::Symbol {
                        latex,
                        unicode,
                        typst,
                        is_op,
                    } if is_bigop(&latex) => MathNode::UnderOver {
                        op: Box::new(MathNode::Symbol {
                            latex,
                            unicode,
                            typst,
                            is_op,
                        }),
                        under: Some(Box::new(sub)),
                        over: None,
                    },
                    MathNode::UnderOver {
                        op,
                        under: None,
                        over,
                    } => MathNode::UnderOver {
                        op,
                        under: Some(Box::new(sub)),
                        over,
                    },
                    b => MathNode::Sub {
                        base: Box::new(b),
                        sub: Box::new(sub),
                    },
                };
                continue;
            }

            break;
        }

        Ok(current)
    }
}

fn is_bigop(latex: &str) -> bool {
    matches!(
        latex,
        "sum"
            | "prod"
            | "coprod"
            | "int"
            | "iint"
            | "iiint"
            | "oint"
            | "bigcup"
            | "bigcap"
            | "lim"
            | "liminf"
            | "limsup"
            | "max"
            | "min"
            | "sup"
            | "inf"
    )
}
