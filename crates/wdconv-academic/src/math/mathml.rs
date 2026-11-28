//! MathML Core emitter for MathTree (Spec 06 §3).

use super::ast::*;

/// Convert a MathNode into valid MathML Core XML markup.
pub fn emit_mathml(node: &MathNode, display: bool) -> String {
    let mut out = String::with_capacity(128);
    let disp = if display { "block" } else { "inline" };
    out.push_str(&format!(
        "<math display=\"{disp}\" xmlns=\"http://www.w3.org/1998/Math/MathML\">"
    ));
    emit_node(node, &mut out);
    out.push_str("</math>");
    out
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn emit_node(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(nodes) => {
            out.push_str("<mrow>");
            for n in nodes {
                emit_node(n, out);
            }
            out.push_str("</mrow>");
        }
        MathNode::Ident(s) => {
            out.push_str(&format!("<mi>{}</mi>", escape_xml(s)));
        }
        MathNode::Number(s) => {
            out.push_str(&format!("<mn>{}</mn>", escape_xml(s)));
        }
        MathNode::Op(s) => {
            out.push_str(&format!("<mo>{}</mo>", escape_xml(s)));
        }
        MathNode::Symbol { unicode, is_op, .. } => {
            let tag = if *is_op { "mo" } else { "mi" };
            out.push_str(&format!("<{tag}>{}</{tag}>", escape_xml(unicode)));
        }
        MathNode::Frac { num, den, .. } => {
            out.push_str("<mfrac>");
            emit_node(num, out);
            emit_node(den, out);
            out.push_str("</mfrac>");
        }
        MathNode::Sup { base, exp } => {
            out.push_str("<msup>");
            emit_node(base, out);
            emit_node(exp, out);
            out.push_str("</msup>");
        }
        MathNode::Sub { base, sub } => {
            out.push_str("<msub>");
            emit_node(base, out);
            emit_node(sub, out);
            out.push_str("</msub>");
        }
        MathNode::SubSup { base, sub, exp } => {
            out.push_str("<msubsup>");
            emit_node(base, out);
            emit_node(sub, out);
            emit_node(exp, out);
            out.push_str("</msubsup>");
        }
        MathNode::Root {
            index: None,
            radicand,
        } => {
            out.push_str("<msqrt>");
            emit_node(radicand, out);
            out.push_str("</msqrt>");
        }
        MathNode::Root {
            index: Some(idx),
            radicand,
        } => {
            out.push_str("<mroot>");
            emit_node(radicand, out);
            emit_node(idx, out);
            out.push_str("</mroot>");
        }
        MathNode::Delimited {
            open,
            close,
            content,
        } => {
            out.push_str("<mrow>");
            if !open.is_empty() {
                out.push_str(&format!("<mo>{}</mo>", escape_xml(open)));
            }
            emit_node(content, out);
            if !close.is_empty() {
                out.push_str(&format!("<mo>{}</mo>", escape_xml(close)));
            }
            out.push_str("</mrow>");
        }
        MathNode::Matrix { kind, rows } => {
            let (open, close) = match kind {
                MatrixKind::Pmatrix => (Some("("), Some(")")),
                MatrixKind::Bmatrix => (Some("["), Some("]")),
                MatrixKind::Vmatrix => (Some("|"), Some("|")),
                MatrixKind::Vvmatrix => (Some("‖"), Some("‖")),
                MatrixKind::Cases => (Some("{"), None),
                _ => (None, None),
            };

            if open.is_some() || close.is_some() {
                out.push_str("<mrow>");
            }
            if let Some(op) = open {
                out.push_str(&format!("<mo>{}</mo>", escape_xml(op)));
            }

            out.push_str("<mtable>");
            for row in rows {
                out.push_str("<mtr>");
                for cell in row {
                    out.push_str("<mtd>");
                    emit_node(cell, out);
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable>");

            if let Some(cl) = close {
                out.push_str(&format!("<mo>{}</mo>", escape_xml(cl)));
            }
            if open.is_some() || close.is_some() {
                out.push_str("</mrow>");
            }
        }
        MathNode::UnderOver { op, under, over } => match (under, over) {
            (Some(u), Some(o)) => {
                out.push_str("<munderover>");
                emit_node(op, out);
                emit_node(u, out);
                emit_node(o, out);
                out.push_str("</munderover>");
            }
            (Some(u), None) => {
                out.push_str("<munder>");
                emit_node(op, out);
                emit_node(u, out);
                out.push_str("</munder>");
            }
            (None, Some(o)) => {
                out.push_str("<mover>");
                emit_node(op, out);
                emit_node(o, out);
                out.push_str("</mover>");
            }
            (None, None) => emit_node(op, out),
        },
        MathNode::Accent { accent, base } => {
            let acc_sym = match accent.as_str() {
                "hat" => "^",
                "bar" => "¯",
                "tilde" => "~",
                "vec" => "→",
                "dot" => "˙",
                "ddot" => "¨",
                "overline" => "‾",
                "underline" => "_",
                _ => "^",
            };
            if accent == "underline" {
                out.push_str("<munder>");
                emit_node(base, out);
                out.push_str(&format!("<mo>{}</mo>", escape_xml(acc_sym)));
                out.push_str("</munder>");
            } else {
                out.push_str("<mover>");
                emit_node(base, out);
                out.push_str(&format!("<mo>{}</mo>", escape_xml(acc_sym)));
                out.push_str("</mover>");
            }
        }
        MathNode::Styled { style, content } => {
            let variant = match style {
                MathStyle::Bold | MathStyle::BoldMath => "bold",
                MathStyle::Italic => "italic",
                MathStyle::Roman => "normal",
                MathStyle::Blackboard => "double-struck",
                MathStyle::Calligraphic => "script",
                MathStyle::SansSerif => "sans-serif",
                MathStyle::Typewriter => "monospace",
            };
            out.push_str(&format!("<mstyle mathvariant=\"{variant}\">"));
            emit_node(content, out);
            out.push_str("</mstyle>");
        }
        MathNode::Text(s) => {
            out.push_str(&format!("<mtext>{}</mtext>", escape_xml(s)));
        }
        MathNode::Space(sp) => {
            let width = match sp {
                MathSpace::Thin => "0.166em",
                MathSpace::Medium => "0.222em",
                MathSpace::Thick => "0.277em",
                MathSpace::Negative => "-0.166em",
                MathSpace::Quad => "1em",
                MathSpace::Qquad => "2em",
            };
            out.push_str(&format!("<mspace width=\"{width}\" />"));
        }
        MathNode::Binom { top, bottom } => {
            out.push_str("<mrow><mo>(</mo><mfrac linethickness=\"0\">");
            emit_node(top, out);
            emit_node(bottom, out);
            out.push_str("</mfrac><mo>)</mo></mrow>");
        }
    }
}
