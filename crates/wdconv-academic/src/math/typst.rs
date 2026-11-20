//! Typst math emitter for MathTree (Spec 06 §3).

use super::ast::*;

/// Convert a MathNode into valid Typst math syntax.
pub fn emit_typst_math(node: &MathNode, display: bool) -> String {
    let mut inner = String::with_capacity(128);
    emit_node(node, &mut inner);
    let trimmed = inner.trim();
    if display {
        format!("$ {trimmed} $")
    } else {
        format!("${trimmed}$")
    }
}

fn emit_node(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(nodes) => {
            for (i, n) in nodes.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                emit_node(n, out);
            }
        }
        MathNode::Ident(s) => {
            out.push_str(s);
        }
        MathNode::Number(s) => {
            out.push_str(s);
        }
        MathNode::Op(s) => {
            match s.as_str() {
                "*" => out.push_str("dot"),
                "\\" => out.push('\\'),
                other => out.push_str(other),
            }
        }
        MathNode::Symbol { typst, .. } => {
            out.push_str(typst);
        }
        MathNode::Frac { num, den, .. } => {
            out.push('(');
            emit_node(num, out);
            out.push_str(") / (");
            emit_node(den, out);
            out.push(')');
        }
        MathNode::Sup { base, exp } => {
            emit_atom_or_paren(base, out);
            out.push('^');
            emit_atom_or_paren(exp, out);
        }
        MathNode::Sub { base, sub } => {
            emit_atom_or_paren(base, out);
            out.push('_');
            emit_atom_or_paren(sub, out);
        }
        MathNode::SubSup { base, sub, exp } => {
            emit_atom_or_paren(base, out);
            out.push('_');
            emit_atom_or_paren(sub, out);
            out.push('^');
            emit_atom_or_paren(exp, out);
        }
        MathNode::Root { index: None, radicand } => {
            out.push_str("sqrt(");
            emit_node(radicand, out);
            out.push(')');
        }
        MathNode::Root { index: Some(idx), radicand } => {
            out.push_str("root(");
            emit_node(idx, out);
            out.push_str(", ");
            emit_node(radicand, out);
            out.push(')');
        }
        MathNode::Delimited { open, close, content } => {
            if open == "(" && close == ")" {
                out.push('(');
                emit_node(content, out);
                out.push(')');
            } else if open == "[" && close == "]" {
                out.push('[');
                emit_node(content, out);
                out.push(']');
            } else if open == "{" && close == "}" {
                out.push_str("lr({ ");
                emit_node(content, out);
                out.push_str(" })");
            } else {
                out.push_str(&format!("lr({open} "));
                emit_node(content, out);
                out.push_str(&format!(" {close})"));
            }
        }
        MathNode::Matrix { kind, rows } => {
            match kind {
                MatrixKind::Cases => {
                    out.push_str("cases(");
                    for (r_idx, row) in rows.iter().enumerate() {
                        if r_idx > 0 {
                            out.push_str(", ");
                        }
                        for (c_idx, cell) in row.iter().enumerate() {
                            if c_idx > 0 {
                                out.push_str(" & ");
                            }
                            emit_node(cell, out);
                        }
                    }
                    out.push(')');
                }
                _ => {
                    let delim_opt = match kind {
                        MatrixKind::Pmatrix => "delim: \"(\"",
                        MatrixKind::Bmatrix => "delim: \"[\"",
                        MatrixKind::Vmatrix => "delim: \"|\"",
                        MatrixKind::Vvmatrix => "delim: \"||\"",
                        _ => "",
                    };
                    out.push_str("mat(");
                    if !delim_opt.is_empty() {
                        out.push_str(delim_opt);
                        if !rows.is_empty() {
                            out.push_str(", ");
                        }
                    }
                    for (r_idx, row) in rows.iter().enumerate() {
                        if r_idx > 0 {
                            out.push_str("; ");
                        }
                        for (c_idx, cell) in row.iter().enumerate() {
                            if c_idx > 0 {
                                out.push_str(", ");
                            }
                            emit_node(cell, out);
                        }
                    }
                    out.push(')');
                }
            }
        }
        MathNode::UnderOver { op, under, over } => {
            emit_node(op, out);
            if let Some(u) = under {
                out.push('_');
                emit_atom_or_paren(u, out);
            }
            if let Some(o) = over {
                out.push('^');
                emit_atom_or_paren(o, out);
            }
        }
        MathNode::Accent { accent, base } => {
            let typst_acc = match accent.as_str() {
                "hat" => "hat",
                "bar" => "macron",
                "tilde" => "tilde",
                "vec" => "arrow",
                "dot" => "dot",
                "ddot" => "dot.double",
                "overline" => "overline",
                "underline" => "underline",
                _ => "hat",
            };
            out.push_str(&format!("{typst_acc}("));
            emit_node(base, out);
            out.push(')');
        }
        MathNode::Styled { style, content } => {
            let func = match style {
                MathStyle::Bold | MathStyle::BoldMath => "bold",
                MathStyle::Italic => "italic",
                MathStyle::Roman => "upright",
                MathStyle::Blackboard => "bb",
                MathStyle::Calligraphic => "cal",
                MathStyle::SansSerif => "sans",
                MathStyle::Typewriter => "mono",
            };
            out.push_str(&format!("{func}("));
            emit_node(content, out);
            out.push(')');
        }
        MathNode::Text(s) => {
            out.push_str(&format!("\"{}\"", s.replace('"', "\\\"")));
        }
        MathNode::Space(sp) => {
            match sp {
                MathSpace::Thin | MathSpace::Medium | MathSpace::Thick => out.push(' '),
                MathSpace::Quad => out.push_str(" quad "),
                MathSpace::Qquad => out.push_str(" wide "),
                MathSpace::Negative => {}
            }
        }
        MathNode::Binom { top, bottom } => {
            out.push_str("binom(");
            emit_node(top, out);
            out.push_str(", ");
            emit_node(bottom, out);
            out.push(')');
        }
    }
}

fn emit_atom_or_paren(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Ident(s) if s.len() == 1 => out.push_str(s),
        MathNode::Number(s) => out.push_str(s),
        MathNode::Symbol { typst, .. } => out.push_str(typst),
        _ => {
            out.push('(');
            emit_node(node, out);
            out.push(')');
        }
    }
}
