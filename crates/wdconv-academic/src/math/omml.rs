//! Office Open XML Math (OMML) emitter for MathTree (Spec 06 §3).

use super::ast::*;

const OMML_NS: &str = "xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"";

/// Convert a MathNode into valid OMML XML markup.
pub fn emit_omml(node: &MathNode, display: bool) -> String {
    let mut inner = String::with_capacity(128);
    emit_node(node, &mut inner);
    if display {
        format!("<m:oMathPara {OMML_NS}><m:oMath>{inner}</m:oMath></m:oMathPara>")
    } else {
        format!("<m:oMath {OMML_NS}>{inner}</m:oMath>")
    }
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
            for n in nodes {
                emit_node(n, out);
            }
        }
        MathNode::Ident(s) | MathNode::Number(s) | MathNode::Op(s) => {
            out.push_str(&format!("<m:r><m:t>{}</m:t></m:r>", escape_xml(s)));
        }
        MathNode::Symbol { unicode, .. } => {
            out.push_str(&format!("<m:r><m:t>{}</m:t></m:r>", escape_xml(unicode)));
        }
        MathNode::Frac { num, den, .. } => {
            out.push_str("<m:f><m:num>");
            emit_node(num, out);
            out.push_str("</m:num><m:den>");
            emit_node(den, out);
            out.push_str("</m:den></m:f>");
        }
        MathNode::Sup { base, exp } => {
            out.push_str("<m:sSup><m:e>");
            emit_node(base, out);
            out.push_str("</m:e><m:sup>");
            emit_node(exp, out);
            out.push_str("</m:sup></m:sSup>");
        }
        MathNode::Sub { base, sub } => {
            out.push_str("<m:sSub><m:e>");
            emit_node(base, out);
            out.push_str("</m:e><m:sub>");
            emit_node(sub, out);
            out.push_str("</m:sub></m:sSub>");
        }
        MathNode::SubSup { base, sub, exp } => {
            out.push_str("<m:sSubSup><m:e>");
            emit_node(base, out);
            out.push_str("</m:e><m:sub>");
            emit_node(sub, out);
            out.push_str("</m:sub><m:sup>");
            emit_node(exp, out);
            out.push_str("</m:sup></m:sSubSup>");
        }
        MathNode::Root {
            index: None,
            radicand,
        } => {
            out.push_str("<m:rad><m:radPr><m:degHide m:val=\"1\" /></m:radPr><m:deg /><m:e>");
            emit_node(radicand, out);
            out.push_str("</m:e></m:rad>");
        }
        MathNode::Root {
            index: Some(idx),
            radicand,
        } => {
            out.push_str("<m:rad><m:deg>");
            emit_node(idx, out);
            out.push_str("</m:deg><m:e>");
            emit_node(radicand, out);
            out.push_str("</m:e></m:rad>");
        }
        MathNode::Delimited {
            open,
            close,
            content,
        } => {
            out.push_str("<m:d><m:dPr>");
            if !open.is_empty() {
                out.push_str(&format!("<m:begChr m:val=\"{}\" />", escape_xml(open)));
            }
            if !close.is_empty() {
                out.push_str(&format!("<m:endChr m:val=\"{}\" />", escape_xml(close)));
            }
            out.push_str("</m:dPr><m:e>");
            emit_node(content, out);
            out.push_str("</m:e></m:d>");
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
                out.push_str("<m:d><m:dPr>");
                if let Some(op) = open {
                    out.push_str(&format!("<m:begChr m:val=\"{}\" />", escape_xml(op)));
                }
                if let Some(cl) = close {
                    out.push_str(&format!("<m:endChr m:val=\"{}\" />", escape_xml(cl)));
                }
                out.push_str("</m:dPr><m:e>");
            }

            out.push_str("<m:m>");
            for row in rows {
                out.push_str("<m:mr>");
                for cell in row {
                    out.push_str("<m:e>");
                    emit_node(cell, out);
                    out.push_str("</m:e>");
                }
                out.push_str("</m:mr>");
            }
            out.push_str("</m:m>");

            if open.is_some() || close.is_some() {
                out.push_str("</m:e></m:d>");
            }
        }
        MathNode::UnderOver { op, under, over } => {
            // Emitted as n-ary operator or limit
            let chr = match op.as_ref() {
                MathNode::Symbol { unicode, .. } => unicode.as_str(),
                _ => "∑",
            };
            out.push_str(&format!(
                "<m:nary><m:naryPr><m:chr m:val=\"{}\" /></m:naryPr><m:sub>",
                escape_xml(chr)
            ));
            if let Some(u) = under {
                emit_node(u, out);
            }
            out.push_str("</m:sub><m:sup>");
            if let Some(o) = over {
                emit_node(o, out);
            }
            out.push_str("</m:sup><m:e /></m:nary>");
        }
        MathNode::Accent { accent, base } => {
            let acc_chr = match accent.as_str() {
                "hat" => "^",
                "bar" => "¯",
                "tilde" => "~",
                "vec" => "→",
                "dot" => "˙",
                "ddot" => "¨",
                "overline" => "‾",
                _ => "^",
            };
            out.push_str(&format!(
                "<m:acc><m:accPr><m:chr m:val=\"{}\" /></m:accPr><m:e>",
                escape_xml(acc_chr)
            ));
            emit_node(base, out);
            out.push_str("</m:e></m:acc>");
        }
        MathNode::Styled { content, .. } => {
            // In OMML, font styles are applied to m:rPr
            emit_node(content, out);
        }
        MathNode::Text(s) => {
            out.push_str(&format!(
                "<m:r><m:rPr><m:nor /></m:rPr><m:t>{}</m:t></m:r>",
                escape_xml(s)
            ));
        }
        MathNode::Space(_) => {
            out.push_str("<m:r><m:t> </m:t></m:r>");
        }
        MathNode::Binom { top, bottom } => {
            out.push_str(
                "<m:d><m:dPr><m:begChr m:val=\"(\" /><m:endChr m:val=\")\" /></m:dPr><m:e>",
            );
            out.push_str("<m:f><m:fPr><m:type m:val=\"noBar\" /></m:fPr><m:num>");
            emit_node(top, out);
            out.push_str("</m:num><m:den>");
            emit_node(bottom, out);
            out.push_str("</m:den></m:f></m:e></m:d>");
        }
    }
}
