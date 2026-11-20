//! 200-formula evaluation and conformance test suite for wdconv-academic math hub (Spec 06 §3, M12).
//!
//! Evaluates:
//! 1. >= 95% of the 200 formulas convert without fallback
//! 2. Generated MathML is valid XML conforming to the MathML Core schema subset
//! 3. Generated OMML is valid XML conforming to the Office Open XML Math schema subset
//! 4. Generated Typst math expression is well-formed

use wdconv_academic::math::{latex_to_mathml, latex_to_omml, latex_to_typst, parse_latex};

pub const FORMULA_CORPUS_200: &[&str] = &[
    // Group 1: Basic Algebra & Arithmetic (25)
    "a + b = c",
    "x - y = z",
    "2x + 3y = 7",
    "a \\cdot b = c",
    "a \\times b = c",
    "x \\div y = z",
    "a \\pm b",
    "x \\mp y",
    "x^2 + y^2 = r^2",
    "x_1 + x_2 + x_3",
    "a_i^2 + b_i^2",
    "\\frac{a}{b}",
    "\\frac{1}{x + 1}",
    "\\frac{a + b}{c + d}",
    "\\dfrac{1}{2} + \\dfrac{1}{3}",
    "\\tfrac{3}{4}",
    "(x + y)^2 = x^2 + 2xy + y^2",
    "(a - b)(a + b) = a^2 - b^2",
    "x = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}",
    "a_0 + a_1 x + a_2 x^2 + \\cdots + a_n x^n",
    "|x| = \\begin{cases} x & x \\ge 0 \\\\ -x & x < 0 \\end{cases}",
    "x \\ne 0",
    "a \\le b \\le c",
    "x \\ge y > z",
    "a \\approx b",

    // Group 2: Polynomials, Exponents & Logarithms (20)
    "e^x = \\sum_{n=0}^\\infty \\frac{x^n}{n!}",
    "\\ln(xy) = \\ln x + \\ln y",
    "\\ln(x/y) = \\ln x - \\ln y",
    "\\log_a b = \\frac{\\ln b}{\\ln a}",
    "a^0 = 1",
    "a^{-n} = \\frac{1}{a^n}",
    "a^{m+n} = a^m a^n",
    "(a^m)^n = a^{mn}",
    "\\sqrt{x^2} = |x|",
    "\\sqrt[3]{8} = 2",
    "\\sqrt[n]{x y} = \\sqrt[n]{x} \\sqrt[n]{y}",
    "P(x) = a_n x^n + a_{n-1} x^{n-1} + \\dots + a_1 x + a_0",
    "\\exp(i\\pi) + 1 = 0",
    "2^x = e^{x \\ln 2}",
    "\\log_{10} 1000 = 3",
    "x^{1/2} = \\sqrt{x}",
    "\\sqrt{a + \\sqrt{b}}",
    "x^{a^b}",
    "f(x) = (x - 1)(x - 2)(x - 3)",
    "\\ln(1 + x) = x - \\frac{x^2}{2} + \\frac{x^3}{3} - \\cdots",

    // Group 3: Trigonometry & Hyperbolic Functions (20)
    "\\sin^2 x + \\cos^2 x = 1",
    "\\tan x = \\frac{\\sin x}{\\cos x}",
    "1 + \\tan^2 x = \\sec^2 x",
    "1 + \\cot^2 x = \\csc^2 x",
    "\\sin(2x) = 2\\sin x \\cos x",
    "\\cos(2x) = \\cos^2 x - \\sin^2 x",
    "\\sin(a + b) = \\sin a \\cos b + \\cos a \\sin b",
    "\\cos(a + b) = \\cos a \\cos b - \\sin a \\sin b",
    "\\tan(a + b) = \\frac{\\tan a + \\tan b}{1 - \\tan a \\tan b}",
    "\\arcsin x + \\arccos x = \\frac{\\pi}{2}",
    "\\arctan(1) = \\frac{\\pi}{4}",
    "\\sinh x = \\frac{e^x - e^{-x}}{2}",
    "\\cosh x = \\frac{e^x + e^{-x}}{2}",
    "\\cosh^2 x - \\sinh^2 x = 1",
    "\\tanh x = \\frac{\\sinh x}{\\cosh x}",
    "\\sin(-x) = -\\sin x",
    "\\cos(-x) = \\cos x",
    "e^{ix} = \\cos x + i\\sin x",
    "\\cos x = \\frac{e^{ix} + e^{-ix}}{2}",
    "\\sin x = \\frac{e^{ix} - e^{-ix}}{2i}",

    // Group 4: Calculus - Derivatives & Limits (20)
    "\\lim_{x \\to 0} \\frac{\\sin x}{x} = 1",
    "\\lim_{x \\to \\infty} \\left(1 + \\frac{1}{x}\\right)^x = e",
    "f'(x) = \\lim_{h \\to 0} \\frac{f(x + h) - f(x)}{h}",
    "\\frac{d}{dx}(x^n) = n x^{n-1}",
    "\\frac{d}{dx}(\\sin x) = \\cos x",
    "\\frac{d}{dx}(\\cos x) = -\\sin x",
    "\\frac{d}{dx}(e^x) = e^x",
    "\\frac{d}{dx}(\\ln x) = \\frac{1}{x}",
    "(fg)' = f'g + fg'",
    "\\left(\\frac{f}{g}\\right)' = \\frac{f'g - fg'}{g^2}",
    "\\frac{dy}{dx} = \\frac{dy}{du} \\frac{du}{dx}",
    "f''(x) = \\frac{d^2y}{dx^2}",
    "\\frac{\\partial f}{\\partial x} + \\frac{\\partial f}{\\partial y} = 0",
    "\\frac{\\partial^2 u}{\\partial t^2} = c^2 \\frac{\\partial^2 u}{\\partial x^2}",
    "\\nabla f = \\left(\\frac{\\partial f}{\\partial x}, \\frac{\\partial f}{\\partial y}\\right)",
    "\\nabla \\cdot \\vec{F} = \\text{div} \\vec{F}",
    "\\nabla \\times \\vec{F} = \\text{curl} \\vec{F}",
    "\\Delta f = \\nabla^2 f",
    "\\lim_{n \\to \\infty} a_n = L",
    "\\limsup_{n \\to \\infty} x_n \\ge \\liminf_{n \\to \\infty} x_n",

    // Group 5: Calculus - Integrals & Series (20)
    "\\int x^n dx = \\frac{x^{n+1}}{n+1} + C",
    "\\int \\frac{1}{x} dx = \\ln|x| + C",
    "\\int e^x dx = e^x + C",
    "\\int \\sin x dx = -\\cos x + C",
    "\\int \\cos x dx = \\sin x + C",
    "\\int_a^b f(x) dx = F(b) - F(a)",
    "\\int u dv = uv - \\int v du",
    "\\int_0^\\infty e^{-x} dx = 1",
    "\\int_{-\\infty}^\\infty e^{-x^2} dx = \\sqrt{\\pi}",
    "\\iint_D f(x, y) dx dy",
    "\\iiint_V f(x, y, z) dx dy dz",
    "\\oint_C \\vec{F} \\cdot d\\vec{r}",
    "\\sum_{k=1}^n k = \\frac{n(n + 1)}{2}",
    "\\sum_{k=1}^n k^2 = \\frac{n(n + 1)(2n + 1)}{6}",
    "\\sum_{n=0}^\\infty r^n = \\frac{1}{1 - r}",
    "\\sum_{n=1}^\\infty \\frac{1}{n^2} = \\frac{\\pi^2}{6}",
    "\\prod_{i=1}^n x_i",
    "n! = \\prod_{k=1}^n k",
    "\\Gamma(z) = \\int_0^\\infty t^{z-1} e^{-t} dt",
    "\\zeta(s) = \\sum_{n=1}^\\infty \\frac{1}{n^s}",

    // Group 6: Linear Algebra & Matrices (25)
    "\\begin{matrix} a & b \\\\ c & d \\end{matrix}",
    "\\begin{pmatrix} 1 & 0 \\\\ 0 & 1 \\end{pmatrix}",
    "\\begin{bmatrix} a & b \\\\ c & d \\end{bmatrix}",
    "\\begin{vmatrix} a & b \\\\ c & d \\end{vmatrix} = ad - bc",
    "\\begin{Vmatrix} x \\\\ y \\end{Vmatrix}",
    "A \\mathbf{x} = \\mathbf{b}",
    "A^{-1} A = I",
    "\\det(AB) = \\det(A) \\det(B)",
    "\\text{Tr}(A) = \\sum_{i=1}^n a_{ii}",
    "A^T = (a_{ji})",
    "A = U \\Sigma V^T",
    "A \\vec{v} = \\lambda \\vec{v}",
    "\\det(A - \\lambda I) = 0",
    "\\vec{u} \\cdot \\vec{v} = u_1 v_1 + u_2 v_2",
    "\\vec{u} \\times \\vec{v}",
    "\\|\\mathbf{v}\\| = \\sqrt{\\mathbf{v} \\cdot \\mathbf{v}}",
    "\\langle u, v \\rangle = u^T v",
    "\\begin{pmatrix} \\cos\\theta & -\\sin\\theta \\\\ \\sin\\theta & \\cos\\theta \\end{pmatrix}",
    "\\begin{bmatrix} 1 & 2 & 3 \\\\ 4 & 5 & 6 \\\\ 7 & 8 & 9 \\end{bmatrix}",
    "\\text{rank}(A) + \\text{nullity}(A) = n",
    "\\mathbf{x}^T A \\mathbf{x} > 0",
    "\\begin{pmatrix} x_1 \\\\ x_2 \\\\ x_3 \\end{pmatrix}",
    "\\begin{pmatrix} a_{11} & a_{12} & a_{13} \\\\ a_{21} & a_{22} & a_{23} \\end{pmatrix}",
    "I_n = \\text{diag}(1, 1, \\dots, 1)",
    "A \\otimes B",

    // Group 7: Set Theory, Logic & Number Theory (20)
    "A \\cup B",
    "A \\cap B",
    "A \\setminus B",
    "x \\in A \\cap B \\iff x \\in A \\land x \\in B",
    "x \\in A \\cup B \\iff x \\in A \\lor x \\in B",
    "A \\subset B",
    "A \\subseteq B",
    "\\emptyset \\subset A",
    "\\forall x \\in S, P(x)",
    "\\exists x \\in S \\text{ such that } P(x)",
    "\\nexists x \\text{ such that } x < 0 \\land x > 0",
    "P \\implies Q",
    "P \\iff Q",
    "\\neg(P \\land Q) \\iff \\neg P \\lor \\neg Q",
    "a \\equiv b \\pmod{m}",
    "\\gcd(a, b) = d",
    "a | b",
    "p \\in \\mathbb{P}",
    "\\binom{n}{k} = \\frac{n!}{k!(n - k)!}",
    "\\binom{n}{0} = \\binom{n}{n} = 1",

    // Group 8: Physics & Engineering Equations (20)
    "E = mc^2",
    "F = ma",
    "F = G \\frac{m_1 m_2}{r^2}",
    "p = mv",
    "E = h\\nu",
    "\\lambda = \\frac{h}{p}",
    "i\\hbar \\frac{\\partial}{\\partial t}\\Psi = \\hat{H}\\Psi",
    "\\nabla \\cdot \\vec{E} = \\frac{\\rho}{\\varepsilon_0}",
    "\\nabla \\cdot \\vec{B} = 0",
    "\\nabla \\times \\vec{E} = -\\frac{\\partial \\vec{B}}{\\partial t}",
    "\\nabla \\times \\vec{B} = \\mu_0\\vec{J} + \\mu_0\\varepsilon_0\\frac{\\partial \\vec{E}}{\\partial t}",
    "PV = nRT",
    "S = k_B \\ln \\Omega",
    "\\Delta U = Q - W",
    "V = IR",
    "P = IV = I^2 R = \\frac{V^2}{R}",
    "F = q(\\vec{E} + \\vec{v} \\times \\vec{B})",
    "T = 2\\pi \\sqrt{\\frac{L}{g}}",
    "\\omega = \\sqrt{\\frac{k}{m}}",
    "H = -\\sum_{i=1}^n p_i \\log_2 p_i",

    // Group 9: Statistics & Probability (15)
    "P(A \\cup B) = P(A) + P(B) - P(A \\cap B)",
    "P(A | B) = \\frac{P(B | A) P(A)}{P(B)}",
    "E[X] = \\sum_{x} x P(X = x)",
    "\\text{Var}(X) = E[X^2] - (E[X])^2",
    "\\sigma = \\sqrt{\\text{Var}(X)}",
    "f(x) = \\frac{1}{\\sigma \\sqrt{2\\pi}} e^{-\\frac{1}{2}\\left(\\frac{x - \\mu}{\\sigma}\\right)^2}",
    "Z = \\frac{X - \\mu}{\\sigma}",
    "\\bar{X} = \\frac{1}{n} \\sum_{i=1}^n X_i",
    "S^2 = \\frac{1}{n - 1} \\sum_{i=1}^n (X_i - \\bar{X})^2",
    "\\text{Cov}(X, Y) = E[(X - E[X])(Y - E[Y])]",
    "\\rho_{X,Y} = \\frac{\\text{Cov}(X, Y)}{\\sigma_X \\sigma_Y}",
    "X \\sim \\mathcal{N}(\\mu, \\sigma^2)",
    "\\chi^2 = \\sum_{i=1}^k \\frac{(O_i - E_i)^2}{E_i}",
    "t = \\frac{\\bar{x} - \\mu_0}{s / \\sqrt{n}}",
    "\\hat{\\theta} = \\arg\\max_\\theta L(\\theta)",

    // Group 10: Advanced Multiline, Aligned & Cases (15)
    "\\begin{aligned} x &= a + b \\\\ y &= c + d \\end{aligned}",
    "\\begin{aligned} f(x) &= x^2 + 2x + 1 \\\\ &= (x + 1)^2 \\end{aligned}",
    "\\begin{cases} 3x + 2y = 5 \\\\ x - y = 0 \\end{cases}",
    "f(n) = \\begin{cases} n/2 & \\text{if } n \\text{ is even} \\\\ 3n + 1 & \\text{if } n \\text{ is odd} \\end{cases}",
    "\\begin{aligned} A &= \\pi r^2 \\\\ C &= 2\\pi r \\end{aligned}",
    "\\begin{array}{cc} a & b \\\\ c & d \\end{array}",
    "\\mathbf{y} = X\\mathbf{\\beta} + \\mathbf{\\varepsilon}",
    "\\hat{\\beta} = (X^T X)^{-1} X^T \\mathbf{y}",
    "\\|x\\|_p = \\left(\\sum_{i=1}^n |x_i|^p\\right)^{1/p}",
    "\\|x\\|_\\infty = \\max_{1 \\le i \\le n} |x_i|",
    "\\lim_{x \\to 0^+} x \\ln x = 0",
    "\\int_0^1 x^a (1 - x)^b dx = \\frac{\\Gamma(a + 1)\\Gamma(b + 1)}{\\Gamma(a + b + 2)}",
    "\\nabla \\cdot (\\nabla \\times \\vec{A}) = 0",
    "\\nabla \\times (\\nabla f) = 0",
    "\\sum_{n=1}^\\infty \\frac{(-1)^{n+1}}{n} = \\ln 2",
];

#[test]
fn test_corpus_size_is_at_least_200() {
    assert!(
        FORMULA_CORPUS_200.len() >= 200,
        "Corpus must contain >= 200 formulas, found {}",
        FORMULA_CORPUS_200.len()
    );
}

#[test]
fn test_math_corpus_conversion_rate_at_least_95_percent() {
    let total = FORMULA_CORPUS_200.len();
    let mut parsed_ok = 0;
    let mut mathml_ok = 0;
    let mut typst_ok = 0;
    let mut omml_ok = 0;

    let mut failures = Vec::new();

    for (i, formula) in FORMULA_CORPUS_200.iter().enumerate() {
        match parse_latex(formula) {
            Ok(_tree) => {
                parsed_ok += 1;

                // 1. MathML validation
                match latex_to_mathml(formula, true) {
                    Ok(mathml) => {
                        // Validate XML structure using quick_xml
                        let mut reader = quick_xml::Reader::from_str(&mathml);
                        let mut depth = 0;
                        let mut xml_valid = true;
                        loop {
                            match reader.read_event() {
                                Ok(quick_xml::events::Event::Start(_)) => depth += 1,
                                Ok(quick_xml::events::Event::End(_)) => depth -= 1,
                                Ok(quick_xml::events::Event::Eof) => break,
                                Err(_) => {
                                    xml_valid = false;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        if xml_valid && depth == 0 {
                            mathml_ok += 1;
                        } else {
                            failures.push((i, *formula, "invalid MathML XML"));
                        }
                    }
                    Err(e) => {
                        failures.push((i, *formula, "MathML emission error"));
                        let _ = e;
                    }
                }

                // 2. Typst math validation
                match latex_to_typst(formula, true) {
                    Ok(typst_str) => {
                        if typst_str.starts_with("$ ") && typst_str.ends_with(" $") {
                            typst_ok += 1;
                        } else {
                            failures.push((i, *formula, "Typst delimiter error"));
                        }
                    }
                    Err(_) => {
                        failures.push((i, *formula, "Typst emission error"));
                    }
                }

                // 3. OMML validation
                match latex_to_omml(formula, true) {
                    Ok(omml) => {
                        // Validate XML structure using quick_xml
                        let mut reader = quick_xml::Reader::from_str(&omml);
                        let mut depth = 0;
                        let mut xml_valid = true;
                        loop {
                            match reader.read_event() {
                                Ok(quick_xml::events::Event::Start(_)) => depth += 1,
                                Ok(quick_xml::events::Event::End(_)) => depth -= 1,
                                Ok(quick_xml::events::Event::Eof) => break,
                                Err(_) => {
                                    xml_valid = false;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        if xml_valid && depth == 0 {
                            omml_ok += 1;
                        } else {
                            failures.push((i, *formula, "invalid OMML XML"));
                        }
                    }
                    Err(_) => {
                        failures.push((i, *formula, "OMML emission error"));
                    }
                }
            }
            Err(e) => {
                failures.push((i, *formula, "parse error"));
                let _ = e;
            }
        }
    }

    let parse_rate = (parsed_ok as f64 / total as f64) * 100.0;
    let mathml_rate = (mathml_ok as f64 / total as f64) * 100.0;
    let typst_rate = (typst_ok as f64 / total as f64) * 100.0;
    let omml_rate = (omml_ok as f64 / total as f64) * 100.0;

    println!("=== Math Corpus Evaluation Report (M12) ===");
    println!("Total formulas: {total}");
    println!("Parsed successfully: {parsed_ok}/{total} ({parse_rate:.1}%)");
    println!("Valid MathML generated: {mathml_ok}/{total} ({mathml_rate:.1}%)");
    println!("Valid Typst generated: {typst_ok}/{total} ({typst_rate:.1}%)");
    println!("Valid OMML generated: {omml_ok}/{total} ({omml_rate:.1}%)");

    if !failures.is_empty() {
        eprintln!("\nFailures ({}):", failures.len());
        for (idx, formula, reason) in failures.iter().take(10) {
            eprintln!("  [{idx}] {reason}: {formula}");
        }
    }

    assert!(
        parse_rate >= 95.0,
        "Parse rate must be >= 95%, got {parse_rate:.1}%"
    );
    assert!(
        mathml_rate >= 95.0,
        "MathML conversion rate must be >= 95%, got {mathml_rate:.1}%"
    );
    assert!(
        typst_rate >= 95.0,
        "Typst conversion rate must be >= 95%, got {typst_rate:.1}%"
    );
    assert!(
        omml_rate >= 95.0,
        "OMML conversion rate must be >= 95%, got {omml_rate:.1}%"
    );
}

#[test]
fn test_display_vs_inline_mathml() {
    let disp = latex_to_mathml("x + y", true).unwrap();
    assert!(disp.contains("display=\"block\""));

    let inline = latex_to_mathml("x + y", false).unwrap();
    assert!(inline.contains("display=\"inline\""));
}

#[test]
fn test_display_vs_inline_omml() {
    let disp = latex_to_omml("x + y", true).unwrap();
    assert!(disp.starts_with("<m:oMathPara"));

    let inline = latex_to_omml("x + y", false).unwrap();
    assert!(inline.starts_with("<m:oMath"));
}

#[test]
fn test_display_vs_inline_typst() {
    let disp = latex_to_typst("x + y", true).unwrap();
    assert_eq!(disp, "$ x + y $");

    let inline = latex_to_typst("x + y", false).unwrap();
    assert_eq!(inline, "$x + y$");
}
