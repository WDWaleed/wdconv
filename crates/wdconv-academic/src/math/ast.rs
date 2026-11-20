//! Typed MathTree intermediate representation for LaTeX math conversion (Spec 06 §3).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FracStyle {
    Default,
    Display,   // \dfrac
    Text,      // \tfrac
    Continued, // \cfrac
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathStyle {
    Bold,         // \mathbf
    Italic,       // \mathit
    Roman,        // \mathrm
    Blackboard,   // \mathbb
    Calligraphic, // \mathcal
    SansSerif,    // \mathsf
    Typewriter,   // \mathtt
    BoldMath,     // \bm
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatrixKind {
    Matrix,   // no delimiters
    Pmatrix,  // ( )
    Bmatrix,  // [ ]
    Vmatrix,  // | |
    Vvmatrix, // || ||
    Aligned,  // align / aligned
    Cases,    // {
    Array,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathSpace {
    Thin,     // \,
    Medium,   // \:
    Thick,    // \;
    Negative, // \!
    Quad,     // \quad
    Qquad,    // \qquad
}

/// A node in the typed math syntax tree.
#[derive(Debug, Clone, PartialEq)]
pub enum MathNode {
    /// Sequence of nodes laid out horizontally.
    Row(Vec<MathNode>),
    /// Identifier / variable (e.g. "x", "y", "a").
    Ident(String),
    /// Number literal (e.g. "123", "3.14").
    Number(String),
    /// Math operator (e.g. "+", "-", "=", "\times", "\le").
    Op(String),
    /// Math symbol (e.g. Greek letter, infinity, partial).
    Symbol {
        latex: String,
        unicode: String,
        typst: String,
        is_op: bool,
    },
    /// Fraction: \frac{num}{den}
    Frac {
        num: Box<MathNode>,
        den: Box<MathNode>,
        style: FracStyle,
    },
    /// Superscript: base^exp
    Sup {
        base: Box<MathNode>,
        exp: Box<MathNode>,
    },
    /// Subscript: base_sub
    Sub {
        base: Box<MathNode>,
        sub: Box<MathNode>,
    },
    /// Subscript + Superscript: base_sub^exp
    SubSup {
        base: Box<MathNode>,
        sub: Box<MathNode>,
        exp: Box<MathNode>,
    },
    /// Root: \sqrt{radicand} or \sqrt[index]{radicand}
    Root {
        index: Option<Box<MathNode>>,
        radicand: Box<MathNode>,
    },
    /// Delimited group: \left( ... \right)
    Delimited {
        open: String,
        close: String,
        content: Box<MathNode>,
    },
    /// Matrix / Table
    Matrix {
        kind: MatrixKind,
        rows: Vec<Vec<MathNode>>,
    },
    /// Under / Over limits (e.g. \sum_{i=0}^n, \lim_{x \to 0})
    UnderOver {
        op: Box<MathNode>,
        under: Option<Box<MathNode>>,
        over: Option<Box<MathNode>>,
    },
    /// Accent: \hat{x}, \vec{v}, \bar{x}, \dot{x}
    Accent {
        accent: String,
        base: Box<MathNode>,
    },
    /// Styled text: \mathbf{x}, \mathbb{R}, etc.
    Styled {
        style: MathStyle,
        content: Box<MathNode>,
    },
    /// Pure text: \text{...}
    Text(String),
    /// Horizontal space: \, \quad, etc.
    Space(MathSpace),
    /// Binomial: \binom{top}{bottom}
    Binom {
        top: Box<MathNode>,
        bottom: Box<MathNode>,
    },
}

impl MathNode {
    /// Simplify an unnecessary single-element Row.
    pub fn simplify(self) -> Self {
        match self {
            MathNode::Row(mut items) if items.len() == 1 => items.pop().unwrap().simplify(),
            other => other,
        }
    }
}
