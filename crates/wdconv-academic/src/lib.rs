//! Academic processing engine for wdconv (Spec 06).
//!
//! Subsystems:
//! - [`math`]: Unified LaTeX math hub converting formulas to MathML Core, Typst, and OMML.
//! - [`crossref`]: Numbered cross-chapter reference index and per-kind counter engine.

pub mod crossref;
pub mod math;
