//! Academic Math Hub (`wdconv-academic::math`) (Spec 06 §3).
//!
//! Converts LaTeX math expressions into a typed [`MathNode`] tree, then emits
//! target-specific math representations:
//! - **MathML Core** for EPUB 3 and HTML (`emit_mathml`)
//! - **Typst math syntax** for PDF (`emit_typst_math`)
//! - **OMML** for Word DOCX (`emit_omml`)

pub mod ast;
pub mod mathml;
pub mod omml;
pub mod parser;
pub mod symbols;
pub mod typst;

pub use ast::*;
pub use mathml::emit_mathml;
pub use omml::emit_omml;
pub use parser::{parse_latex, MathParseError};
pub use typst::emit_typst_math;

/// Convert LaTeX math source to valid MathML Core markup.
pub fn latex_to_mathml(source: &str, display: bool) -> Result<String, MathParseError> {
    let tree = parse_latex(source)?;
    Ok(emit_mathml(&tree, display))
}

/// Convert LaTeX math source to native Typst math syntax.
pub fn latex_to_typst(source: &str, display: bool) -> Result<String, MathParseError> {
    let tree = parse_latex(source)?;
    Ok(emit_typst_math(&tree, display))
}

/// Convert LaTeX math source to Office Open XML Math (OMML) markup.
pub fn latex_to_omml(source: &str, display: bool) -> Result<String, MathParseError> {
    let tree = parse_latex(source)?;
    Ok(emit_omml(&tree, display))
}
