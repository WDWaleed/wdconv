//! Inventory of unsupported or lossy AST nodes when adapting between Pandoc AST and wdconv-ir.

/// Record of an unsupported or lossy AST conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedNode {
    pub node_type: &'static str,
    pub description: &'static str,
}

/// Explicit inventory of unsupported or lossy AST nodes between Pandoc and wdconv-ir.
pub const UNSUPPORTED_NODES: &[(&str, &str)] = &[
    (
        "Callout",
        "wdconv-ir Tag::Callout maps to Pandoc Div with class 'callout-<kind>'; Pandoc AST has no native callout node",
    ),
    (
        "Ruby / RubyText",
        "wdconv-ir Tag::Ruby and Tag::RubyText map to Pandoc Span with class 'ruby'/'ruby-text'; Pandoc AST has no native ruby node",
    ),
    (
        "Table ColWidth",
        "Pandoc ColWidth percentages are not stored in wdconv-ir v1 Table; column alignments and cell contents are preserved",
    ),
    (
        "TableCell Attr",
        "Pandoc table cell Attr metadata is dropped; cell align, colspan, and rowspan are preserved",
    ),
    (
        "Figure short-caption",
        "Pandoc Figure short-caption is omitted; main caption blocks are preserved in Tag::Caption",
    ),
    (
        "Citation noteNum and hash",
        "Pandoc citationNoteNum and citationHash are not represented in wdconv-ir CitationData; key, prefix, suffix, locator, and mode are preserved",
    ),
    (
        "LineBreak in Math",
        "Math source string is preserved directly without tokenizing internal linebreaks into separate atoms",
    ),
];

/// Returns the complete list of known unsupported or lossy nodes.
pub fn unsupported_node_list() -> Vec<UnsupportedNode> {
    UNSUPPORTED_NODES
        .iter()
        .map(|&(node_type, description)| UnsupportedNode {
            node_type,
            description,
        })
        .collect()
}
