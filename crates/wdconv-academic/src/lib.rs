//! Academic processing engine for wdconv (Spec 06).
//!
//! Subsystems:
//! - [`math`]: Unified LaTeX math hub converting formulas to MathML Core, Typst, and OMML.
//! - [`crossref`]: Numbered cross-chapter reference index and per-kind counter engine.
//! - [`bib`]: CSL bibliography loading and citation resolution engine.

pub mod bib;
pub mod crossref;
pub mod math;
