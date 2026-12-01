//! Read-only Typst markup subset reader using `typst-syntax`.
//!
//! Parses `.typ` / `.typst` source into a lossless CST (`typst_syntax::parse`) and translates
//! static markup into IR [`Event`]s without ever evaluating Typst code, scripts, or imports.

use crate::common::{ReadCtx, resolve_image, resolve_link};
use bumpalo::Bump;
use std::collections::VecDeque;
use typst_syntax::{SyntaxKind, SyntaxNode};
use wdconv_core::RawPolicy;
use wdconv_ir::*;

/// Parse read-only Typst markup into an IR [`ReadOutput`].
///
/// Never evaluates Typst code (`#let`, `#set`, `#show`, `#import`, `#include`, `#for`, `#while`,
/// `#if`, `#eval`, `#read`, etc.).
pub fn read_typst<'a>(arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
    if src.len() as u64 > ctx.limits.max_file_bytes {
        let err = StreamError::new(format!(
            "typst source exceeds max_file_bytes ({} > {})",
            src.len(),
            ctx.limits.max_file_bytes
        ));
        return ReadOutput {
            meta: ChapterMeta::default(),
            events: Box::new(std::iter::once(Err(err))),
        };
    }

    let root = typst_syntax::parse(src);
    let title = extract_first_h1(&root);

    let mut translator = TypstTranslator::new(arena, src, ctx);
    let result = translator.translate_markup(&root, 0);
    translator.close_open_blocks();

    let mut out: VecDeque<Result<Event<'a>, StreamError>> =
        translator.events.into_iter().map(Ok).collect();
    if let Err(err) = result {
        out.push_back(Err(err));
    }

    ReadOutput {
        meta: ChapterMeta {
            title,
            language: None,
        },
        events: Box::new(out.into_iter()),
    }
}

/// Extract the plain-text title of the first level-1 `=` heading, if any.
fn extract_first_h1(root: &SyntaxNode) -> Option<String> {
    for child in root.children() {
        if child.kind() == SyntaxKind::Heading && heading_level(child) == 1 {
            let mut text = String::new();
            collect_heading_text(child, &mut text);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn heading_level(node: &SyntaxNode) -> u8 {
    for child in node.children() {
        if child.kind() == SyntaxKind::HeadingMarker {
            let len = child.text().chars().filter(|&c| c == '=').count();
            return (len.clamp(1, 6)) as u8;
        }
    }
    1
}

fn collect_heading_text(node: &SyntaxNode, out: &mut String) {
    for child in node.children() {
        match child.kind() {
            SyntaxKind::HeadingMarker | SyntaxKind::Label => {}
            SyntaxKind::Text | SyntaxKind::Space => out.push_str(child.text()),
            SyntaxKind::Escape => out.push_str(&unescape_typst(child.text())),
            _ => {
                if child.children().next().is_none() {
                    out.push_str(child.text());
                } else {
                    collect_heading_text(child, out);
                }
            }
        }
    }
}

fn unescape_typst(raw: &str) -> String {
    let Some(rest) = raw.strip_prefix('\\') else {
        return raw.to_string();
    };
    if let Some(hex) = rest.strip_prefix("u{").and_then(|s| s.strip_suffix('}'))
        && let Ok(code) = u32::from_str_radix(hex, 16)
        && let Some(ch) = char::from_u32(code)
    {
        return ch.to_string();
    }
    rest.to_string()
}

fn shorthand_text(raw: &str) -> &str {
    match raw {
        "~" => "\u{00A0}",
        "---" => "\u{2014}",
        "--" => "\u{2013}",
        "..." => "\u{2026}",
        "-?" => "\u{00AD}",
        _ => raw,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListGroup {
    None,
    Bullet,
    Enum(u32),
    Term,
}

struct TypstTranslator<'a, 'c> {
    arena: &'a Bump,
    src: &'a str,
    ctx: &'c ReadCtx<'c>,
    events: Vec<Event<'a>>,
    in_paragraph: bool,
    list_group: ListGroup,
    byte_offset: usize,
    footnote_counter: usize,
    pending_footnotes: Vec<(&'a str, SyntaxNode)>,
}

impl<'a, 'c> TypstTranslator<'a, 'c> {
    fn new(arena: &'a Bump, src: &'a str, ctx: &'c ReadCtx<'c>) -> Self {
        Self {
            arena,
            src,
            ctx,
            events: Vec::new(),
            in_paragraph: false,
            list_group: ListGroup::None,
            byte_offset: 0,
            footnote_counter: 0,
            pending_footnotes: Vec::new(),
        }
    }

    fn s(&self, text: &str) -> &'a str {
        self.arena.alloc_str(text)
    }

    fn current_line(&self) -> usize {
        let clamped = self.byte_offset.min(self.src.len());
        self.src[..clamped].bytes().filter(|&b| b == b'\n').count() + 1
    }

    fn advance_offset(&mut self, node: &SyntaxNode) {
        self.byte_offset += node.clone().into_text().len();
    }

    fn check_depth(&self, depth: usize) -> Result<(), StreamError> {
        if depth > self.ctx.limits.max_nesting {
            return Err(StreamError::new(format!(
                "typst nesting depth {} exceeds limit {}",
                depth, self.ctx.limits.max_nesting
            )));
        }
        Ok(())
    }

    fn close_paragraph(&mut self) {
        if self.in_paragraph {
            self.events.push(Event::End(TagKind::Paragraph));
            self.in_paragraph = false;
        }
    }

    fn close_list_group(&mut self) {
        match self.list_group {
            ListGroup::None => {}
            ListGroup::Bullet | ListGroup::Enum(_) => {
                self.events.push(Event::End(TagKind::List));
                self.list_group = ListGroup::None;
            }
            ListGroup::Term => {
                self.events.push(Event::End(TagKind::DefinitionList));
                self.list_group = ListGroup::None;
            }
        }
    }

    fn close_open_blocks(&mut self) {
        self.close_paragraph();
        self.close_list_group();
        if !self.pending_footnotes.is_empty() {
            let pending = std::mem::take(&mut self.pending_footnotes);
            for (label, content_node) in pending {
                self.events
                    .push(Event::Start(Tag::FootnoteDefinition { label }));
                self.events.push(Event::Start(Tag::Paragraph));
                let _ = self.translate_inline_children(&content_node, 1);
                self.events.push(Event::End(TagKind::Paragraph));
                self.events.push(Event::End(TagKind::FootnoteDefinition));
            }
        }
    }

    fn ensure_paragraph(&mut self) {
        self.close_list_group();
        if !self.in_paragraph {
            self.events.push(Event::Start(Tag::Paragraph));
            self.in_paragraph = true;
        }
    }

    fn warn_unsupported(&self, label: &str, node: &SyntaxNode) {
        let line = self.current_line();
        let snippet: String = node
            .clone()
            .into_text()
            .chars()
            .take(60)
            .collect::<String>()
            .replace(['\r', '\n'], " ");
        self.ctx.report.warn(
            "typst-eval-unsupported",
            self.ctx.source,
            format!("line {line}: {label} is not evaluated (`{snippet}`)"),
        );
    }

    fn translate_markup(&mut self, node: &SyntaxNode, depth: usize) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        let children: Vec<&SyntaxNode> = node.children().collect();
        let mut idx = 0;
        while idx < children.len() {
            let child = children[idx];
            match child.kind() {
                SyntaxKind::LineComment | SyntaxKind::BlockComment | SyntaxKind::Shebang => {
                    self.advance_offset(child);
                }
                SyntaxKind::Parbreak => {
                    self.close_paragraph();
                    self.close_list_group();
                    self.advance_offset(child);
                }
                SyntaxKind::Space => {
                    if self.in_paragraph {
                        // Collapse newline whitespace inside a paragraph to a single space
                        // unless it's at the very end before a block.
                        let next_is_block = children.get(idx + 1).is_some_and(|n| is_block_kind(n));
                        if !next_is_block {
                            let text = if child.text().contains('\n') {
                                " "
                            } else {
                                child.text().as_str()
                            };
                            self.events.push(Event::Atom(Atom::Text(self.s(text))));
                        }
                    }
                    self.advance_offset(child);
                }
                SyntaxKind::Heading => {
                    self.close_paragraph();
                    self.close_list_group();
                    let mut id = "";
                    let mut consume = 1;
                    if let Some(next) = children.get(idx + 1) {
                        if next.kind() == SyntaxKind::Label {
                            id = self.extract_label_id(next);
                            consume = 2;
                        } else if next.kind() == SyntaxKind::Space
                            && !next.text().contains('\n')
                            && let Some(after) = children.get(idx + 2)
                            && after.kind() == SyntaxKind::Label
                        {
                            id = self.extract_label_id(after);
                            consume = 3;
                        }
                    }
                    self.translate_heading(child, id, depth + 1)?;
                    for k in 0..consume {
                        self.advance_offset(children[idx + k]);
                    }
                    idx += consume;
                    continue;
                }
                SyntaxKind::ListItem => {
                    self.close_paragraph();
                    if self.list_group != ListGroup::Bullet {
                        self.close_list_group();
                        self.events.push(Event::Start(Tag::List { start: None }));
                        self.list_group = ListGroup::Bullet;
                    }
                    self.translate_list_item(child, depth + 1)?;
                    self.advance_offset(child);
                }
                SyntaxKind::EnumItem => {
                    self.close_paragraph();
                    let start = parse_enum_start(child);
                    if !matches!(self.list_group, ListGroup::Enum(_)) {
                        self.close_list_group();
                        self.events
                            .push(Event::Start(Tag::List { start: Some(start) }));
                        self.list_group = ListGroup::Enum(start);
                    }
                    self.translate_enum_item(child, depth + 1)?;
                    self.advance_offset(child);
                }
                SyntaxKind::TermItem => {
                    self.close_paragraph();
                    if self.list_group != ListGroup::Term {
                        self.close_list_group();
                        self.events.push(Event::Start(Tag::DefinitionList));
                        self.list_group = ListGroup::Term;
                    }
                    self.translate_term_item(child, depth + 1)?;
                    self.advance_offset(child);
                }
                SyntaxKind::Raw if is_block_raw(child) => {
                    self.close_paragraph();
                    self.close_list_group();
                    self.translate_raw_block(child);
                    self.advance_offset(child);
                }
                SyntaxKind::Equation if is_display_equation(child) => {
                    self.close_paragraph();
                    self.close_list_group();
                    self.events.push(Event::Start(Tag::Paragraph));
                    self.translate_equation(child, true);
                    self.events.push(Event::End(TagKind::Paragraph));
                    self.advance_offset(child);
                }
                SyntaxKind::Hash => {
                    // `#` precedes a code expression or keyword in markup.
                    // In typst-syntax, `#` is a sibling before `FuncCall`, `LetBinding`, etc.
                    self.advance_offset(child);
                }
                SyntaxKind::FuncCall => {
                    self.translate_func_call(child, true, depth + 1)?;
                    self.advance_offset(child);
                }
                SyntaxKind::LetBinding
                | SyntaxKind::SetRule
                | SyntaxKind::ShowRule
                | SyntaxKind::ModuleImport
                | SyntaxKind::ModuleInclude
                | SyntaxKind::ForLoop
                | SyntaxKind::WhileLoop
                | SyntaxKind::Conditional
                | SyntaxKind::Contextual
                | SyntaxKind::CodeBlock
                | SyntaxKind::Closure
                | SyntaxKind::Binary
                | SyntaxKind::Unary
                | SyntaxKind::Dict
                | SyntaxKind::Array
                | SyntaxKind::FieldAccess => {
                    self.warn_unsupported(kind_label(child.kind()), child);
                    self.advance_offset(child);
                }
                SyntaxKind::Ident => {
                    // Bare `#ident` in markup (non-evaluated variable/code reference)
                    self.warn_unsupported("identifier expression", child);
                    self.advance_offset(child);
                }
                _ => {
                    self.ensure_paragraph();
                    self.translate_inline(child, depth + 1)?;
                    self.advance_offset(child);
                }
            }
            idx += 1;
        }
        Ok(())
    }

    fn translate_heading(
        &mut self,
        node: &SyntaxNode,
        sibling_id: &str,
        depth: usize,
    ) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        let level = heading_level(node);
        let mut id = sibling_id;
        if id.is_empty() {
            for child in node.children() {
                if child.kind() == SyntaxKind::Label {
                    id = self.extract_label_id(child);
                    break;
                }
            }
        }
        let attr = if id.is_empty() {
            None
        } else {
            make_attr(self.arena, id, &[], &[])
        };
        self.events.push(Event::Start(Tag::Heading { level, attr }));
        let mut skipped_leading_space = false;
        for child in node.children() {
            match child.kind() {
                SyntaxKind::HeadingMarker | SyntaxKind::Label => {}
                SyntaxKind::Space if !skipped_leading_space => {
                    skipped_leading_space = true;
                }
                _ => {
                    skipped_leading_space = true;
                    self.translate_inline(child, depth + 1)?;
                }
            }
        }
        self.events.push(Event::End(TagKind::Heading));
        Ok(())
    }

    fn translate_list_item(&mut self, node: &SyntaxNode, depth: usize) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        self.events
            .push(Event::Start(Tag::ListItem { checked: None }));
        self.events.push(Event::Start(Tag::Plain));
        let mut skipped_marker_space = false;
        for child in node.children() {
            match child.kind() {
                SyntaxKind::ListMarker => {}
                SyntaxKind::Space if !skipped_marker_space => {
                    skipped_marker_space = true;
                }
                SyntaxKind::ListItem => {
                    // Nested list inside item
                    self.events.push(Event::End(TagKind::Plain));
                    self.events.push(Event::Start(Tag::List { start: None }));
                    self.translate_list_item(child, depth + 1)?;
                    self.events.push(Event::End(TagKind::List));
                    self.events.push(Event::Start(Tag::Plain));
                }
                _ => {
                    skipped_marker_space = true;
                    self.translate_inline(child, depth + 1)?;
                }
            }
        }
        self.events.push(Event::End(TagKind::Plain));
        self.events.push(Event::End(TagKind::ListItem));
        Ok(())
    }

    fn translate_enum_item(&mut self, node: &SyntaxNode, depth: usize) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        self.events
            .push(Event::Start(Tag::ListItem { checked: None }));
        self.events.push(Event::Start(Tag::Plain));
        let mut skipped_marker_space = false;
        for child in node.children() {
            match child.kind() {
                SyntaxKind::EnumMarker => {}
                SyntaxKind::Space if !skipped_marker_space => {
                    skipped_marker_space = true;
                }
                _ => {
                    skipped_marker_space = true;
                    self.translate_inline(child, depth + 1)?;
                }
            }
        }
        self.events.push(Event::End(TagKind::Plain));
        self.events.push(Event::End(TagKind::ListItem));
        Ok(())
    }

    fn translate_term_item(&mut self, node: &SyntaxNode, depth: usize) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        // Format: TermMarker Space <term nodes> Colon Space <def nodes>
        let mut in_term = true;
        let mut skipped_marker_space = false;
        let mut skipped_colon_space = false;
        self.events.push(Event::Start(Tag::DefinitionTerm));
        for child in node.children() {
            match child.kind() {
                SyntaxKind::TermMarker => {}
                SyntaxKind::Space if in_term && !skipped_marker_space => {
                    skipped_marker_space = true;
                }
                SyntaxKind::Colon if in_term => {
                    in_term = false;
                    self.events.push(Event::End(TagKind::DefinitionTerm));
                    self.events.push(Event::Start(Tag::DefinitionDef));
                }
                SyntaxKind::Space if !in_term && !skipped_colon_space => {
                    skipped_colon_space = true;
                }
                _ => {
                    if in_term {
                        skipped_marker_space = true;
                    } else {
                        skipped_colon_space = true;
                    }
                    self.translate_inline(child, depth + 1)?;
                }
            }
        }
        if in_term {
            self.events.push(Event::End(TagKind::DefinitionTerm));
        } else {
            self.events.push(Event::End(TagKind::DefinitionDef));
        }
        Ok(())
    }

    fn translate_inline(&mut self, node: &SyntaxNode, depth: usize) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        match node.kind() {
            SyntaxKind::Text => {
                self.events
                    .push(Event::Atom(Atom::Text(self.s(node.text()))));
            }
            SyntaxKind::Space => {
                let text = if node.text().contains('\n') {
                    " "
                } else {
                    node.text().as_str()
                };
                self.events.push(Event::Atom(Atom::Text(self.s(text))));
            }
            SyntaxKind::Linebreak => {
                self.events.push(Event::Atom(Atom::HardBreak));
            }
            SyntaxKind::Escape => {
                let unescaped = unescape_typst(node.text());
                self.events
                    .push(Event::Atom(Atom::Text(self.s(&unescaped))));
            }
            SyntaxKind::Shorthand => {
                let text = shorthand_text(node.text());
                self.events.push(Event::Atom(Atom::Text(self.s(text))));
            }
            SyntaxKind::SmartQuote => {
                self.events
                    .push(Event::Atom(Atom::Text(self.s(node.text()))));
            }
            SyntaxKind::Strong => {
                self.events.push(Event::Start(Tag::Strong));
                self.translate_delimited_children(node, SyntaxKind::Star, depth + 1)?;
                self.events.push(Event::End(TagKind::Strong));
            }
            SyntaxKind::Emph => {
                self.events.push(Event::Start(Tag::Emphasis));
                self.translate_delimited_children(node, SyntaxKind::Underscore, depth + 1)?;
                self.events.push(Event::End(TagKind::Emphasis));
            }
            SyntaxKind::Raw => {
                let (_lang, code) = extract_raw_parts(node);
                self.events.push(Event::Atom(Atom::Code {
                    text: self.s(&code),
                    attr: None,
                }));
            }
            SyntaxKind::Link => {
                let raw = node.text().as_str();
                let url = resolve_link(self.arena, self.ctx, raw);
                self.events.push(Event::Start(Tag::Link {
                    url,
                    title: "",
                    attr: None,
                }));
                self.events.push(Event::Atom(Atom::Text(self.s(raw))));
                self.events.push(Event::End(TagKind::Link));
            }
            SyntaxKind::Label => {
                let id = self.extract_label_id(node);
                if !id.is_empty() {
                    let attr = make_attr(self.arena, id, &[], &[]);
                    self.events.push(Event::Start(Tag::Span { attr }));
                    self.events.push(Event::End(TagKind::Span));
                }
            }
            SyntaxKind::Ref => {
                let (target, supplement) = extract_ref_parts(node);
                let url = self.s(&format!("#{target}"));
                self.events.push(Event::Start(Tag::Link {
                    url,
                    title: "",
                    attr: None,
                }));
                if let Some(supp) = supplement {
                    self.translate_content_block(supp, depth + 1)?;
                } else {
                    self.events.push(Event::Atom(Atom::Text(self.s(target))));
                }
                self.events.push(Event::End(TagKind::Link));
            }
            SyntaxKind::Equation => {
                self.translate_equation(node, false);
            }
            SyntaxKind::Hash => {}
            SyntaxKind::FuncCall => {
                self.translate_func_call(node, false, depth + 1)?;
            }
            SyntaxKind::ContentBlock => {
                self.translate_content_block(node, depth + 1)?;
            }
            SyntaxKind::Markup => {
                self.translate_inline_children(node, depth + 1)?;
            }
            SyntaxKind::LetBinding
            | SyntaxKind::SetRule
            | SyntaxKind::ShowRule
            | SyntaxKind::ModuleImport
            | SyntaxKind::ModuleInclude
            | SyntaxKind::ForLoop
            | SyntaxKind::WhileLoop
            | SyntaxKind::Conditional
            | SyntaxKind::Contextual
            | SyntaxKind::CodeBlock
            | SyntaxKind::Closure
            | SyntaxKind::Binary
            | SyntaxKind::Unary
            | SyntaxKind::Dict
            | SyntaxKind::Array
            | SyntaxKind::FieldAccess
            | SyntaxKind::Ident => {
                self.warn_unsupported(kind_label(node.kind()), node);
            }
            SyntaxKind::LineComment | SyntaxKind::BlockComment | SyntaxKind::Error => {}
            _ => {
                if node.children().next().is_some() {
                    self.translate_inline_children(node, depth + 1)?;
                } else {
                    self.events
                        .push(Event::Atom(Atom::Text(self.s(node.text()))));
                }
            }
        }
        Ok(())
    }

    fn translate_inline_children(
        &mut self,
        node: &SyntaxNode,
        depth: usize,
    ) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        for child in node.children() {
            self.translate_inline(child, depth + 1)?;
        }
        Ok(())
    }

    fn translate_delimited_children(
        &mut self,
        node: &SyntaxNode,
        delim: SyntaxKind,
        depth: usize,
    ) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        for child in node.children() {
            if child.kind() != delim {
                self.translate_inline(child, depth + 1)?;
            }
        }
        Ok(())
    }

    fn translate_content_block(
        &mut self,
        node: &SyntaxNode,
        depth: usize,
    ) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        for child in node.children() {
            match child.kind() {
                SyntaxKind::LeftBracket | SyntaxKind::RightBracket => {}
                SyntaxKind::Markup => self.translate_inline_children(child, depth + 1)?,
                _ => self.translate_inline(child, depth + 1)?,
            }
        }
        Ok(())
    }

    fn translate_raw_block(&mut self, node: &SyntaxNode) {
        let (lang, code) = extract_raw_parts(node);
        let lang_ref = self.s(&lang);
        self.events.push(Event::Start(Tag::CodeBlock {
            lang: lang_ref,
            attr: None,
        }));
        self.events.push(Event::Atom(Atom::Text(self.s(&code))));
        self.events.push(Event::End(TagKind::CodeBlock));
    }

    fn translate_equation(&mut self, node: &SyntaxNode, display: bool) {
        let mut source = String::new();
        for child in node.children() {
            if child.kind() != SyntaxKind::Dollar {
                source.push_str(&child.clone().into_text());
            }
        }
        let trimmed = source.trim();
        self.events.push(Event::Atom(Atom::Math {
            notation: MathNotation::Typst,
            display,
            source: self.s(trimmed),
        }));
    }

    fn extract_label_id(&self, node: &SyntaxNode) -> &'a str {
        let raw = node.text().as_str();
        let inner = raw
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .unwrap_or(raw);
        self.s(inner.trim())
    }

    fn translate_func_call(
        &mut self,
        node: &SyntaxNode,
        at_block_level: bool,
        depth: usize,
    ) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        let Some(callee) = func_callee_name(node) else {
            self.warn_unsupported("dynamic function call", node);
            return Ok(());
        };
        let args_node = node.children().find(|c| c.kind() == SyntaxKind::Args);
        let pos_args: Vec<&SyntaxNode> = args_node.map(positional_args).unwrap_or_default();
        let named_args: Vec<(&str, &SyntaxNode)> =
            args_node.map(named_args_list).unwrap_or_default();

        match callee.as_str() {
            "link" => {
                let Some(raw_url) = pos_args.first().and_then(|n| extract_string_literal(n)) else {
                    self.warn_unsupported("#link with non-literal target", node);
                    return Ok(());
                };
                let url = resolve_link(self.arena, self.ctx, &raw_url);
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Link {
                    url,
                    title: "",
                    attr: None,
                }));
                if let Some(body) = pos_args.get(1) {
                    self.translate_inline(body, depth + 1)?;
                } else {
                    self.events.push(Event::Atom(Atom::Text(self.s(&raw_url))));
                }
                self.events.push(Event::End(TagKind::Link));
            }
            "image" => {
                let Some(raw_path) = pos_args.first().and_then(|n| extract_string_literal(n))
                else {
                    self.warn_unsupported("#image with non-literal path", node);
                    return Ok(());
                };
                let alt = named_args
                    .iter()
                    .find(|(k, _)| *k == "alt")
                    .and_then(|(_, v)| extract_string_literal(v))
                    .unwrap_or_default();
                let url = resolve_image(self.arena, self.ctx, &raw_path);
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Image {
                    url,
                    title: "",
                    attr: None,
                }));
                if !alt.is_empty() {
                    self.events.push(Event::Atom(Atom::Text(self.s(&alt))));
                }
                self.events.push(Event::End(TagKind::Image));
            }
            "strong" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Strong));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Strong));
            }
            "emph" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Emphasis));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Emphasis));
            }
            "underline" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Underline));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Underline));
            }
            "strike" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Strikethrough));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Strikethrough));
            }
            "super" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Superscript));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Superscript));
            }
            "sub" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::Subscript));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Subscript));
            }
            "smallcaps" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Start(Tag::SmallCaps));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::SmallCaps));
            }
            "quote" => {
                let is_block = named_args
                    .iter()
                    .find(|(k, _)| *k == "block")
                    .is_some_and(|(_, v)| v.kind() == SyntaxKind::Bool && v.text() == "true")
                    || at_block_level;
                if is_block {
                    self.close_paragraph();
                    self.close_list_group();
                    self.events.push(Event::Start(Tag::BlockQuote));
                    self.events.push(Event::Start(Tag::Paragraph));
                    if let Some(body) = pos_args.first() {
                        self.translate_inline(body, depth + 1)?;
                    }
                    self.events.push(Event::End(TagKind::Paragraph));
                    self.events.push(Event::End(TagKind::BlockQuote));
                } else {
                    self.events
                        .push(Event::Start(Tag::Quoted(QuoteKind::Double)));
                    if let Some(body) = pos_args.first() {
                        self.translate_inline(body, depth + 1)?;
                    }
                    self.events.push(Event::End(TagKind::Quoted));
                }
            }
            "heading" => {
                self.close_paragraph();
                self.close_list_group();
                let level = named_args
                    .iter()
                    .find(|(k, _)| *k == "level")
                    .and_then(|(_, v)| v.text().parse::<u8>().ok())
                    .unwrap_or(1)
                    .clamp(1, 6);
                self.events
                    .push(Event::Start(Tag::Heading { level, attr: None }));
                if let Some(body) = pos_args.first() {
                    self.translate_inline(body, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Heading));
            }
            "raw" => {
                let text = pos_args
                    .first()
                    .and_then(|n| extract_string_literal(n))
                    .unwrap_or_default();
                let lang = named_args
                    .iter()
                    .find(|(k, _)| *k == "lang")
                    .and_then(|(_, v)| extract_string_literal(v))
                    .unwrap_or_default();
                let is_block = named_args
                    .iter()
                    .find(|(k, _)| *k == "block")
                    .is_some_and(|(_, v)| v.kind() == SyntaxKind::Bool && v.text() == "true");
                if is_block || at_block_level {
                    self.close_paragraph();
                    self.close_list_group();
                    self.events.push(Event::Start(Tag::CodeBlock {
                        lang: self.s(&lang),
                        attr: None,
                    }));
                    self.events.push(Event::Atom(Atom::Text(self.s(&text))));
                    self.events.push(Event::End(TagKind::CodeBlock));
                } else {
                    self.events.push(Event::Atom(Atom::Code {
                        text: self.s(&text),
                        attr: None,
                    }));
                }
            }
            "table" => {
                self.close_paragraph();
                self.close_list_group();
                self.translate_table(&pos_args, &named_args, depth + 1)?;
            }
            "figure" => {
                self.close_paragraph();
                self.close_list_group();
                self.events.push(Event::Start(Tag::Figure { attr: None }));
                if let Some(body) = pos_args.first() {
                    if body.kind() == SyntaxKind::FuncCall {
                        self.translate_func_call(body, false, depth + 1)?;
                    } else {
                        self.events.push(Event::Start(Tag::Paragraph));
                        self.translate_inline(body, depth + 1)?;
                        self.events.push(Event::End(TagKind::Paragraph));
                    }
                }
                if let Some((_, caption)) = named_args.iter().find(|(k, _)| *k == "caption") {
                    self.events.push(Event::Start(Tag::Caption));
                    self.events.push(Event::Start(Tag::Plain));
                    self.translate_inline(caption, depth + 1)?;
                    self.events.push(Event::End(TagKind::Plain));
                    self.events.push(Event::End(TagKind::Caption));
                }
                self.events.push(Event::End(TagKind::Figure));
            }
            "footnote" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.footnote_counter += 1;
                let label = self.s(&format!("fn-{}", self.footnote_counter));
                self.events
                    .push(Event::Atom(Atom::FootnoteReference(label)));
                if let Some(body) = pos_args.first() {
                    self.pending_footnotes.push((label, (*body).clone()));
                }
            }
            "line" => {
                self.close_paragraph();
                self.close_list_group();
                self.events.push(Event::Atom(Atom::Rule));
            }
            "linebreak" => {
                if at_block_level {
                    self.ensure_paragraph();
                }
                self.events.push(Event::Atom(Atom::HardBreak));
            }
            "parbreak" => {
                self.close_paragraph();
            }
            "html.elem" | "raw.html" => {
                // Honor RawPolicy for explicit raw HTML calls if ever encountered
                match self.ctx.raw {
                    RawPolicy::Strip => {
                        self.ctx.report.warn(
                            "raw-html-stripped",
                            self.ctx.source,
                            "raw HTML element stripped in Typst input",
                        );
                    }
                    RawPolicy::Escape | RawPolicy::Allow => {
                        let snippet = self.s(&node.clone().into_text());
                        self.events.push(Event::Atom(Atom::RawInline {
                            format: "html",
                            text: snippet,
                        }));
                    }
                }
            }
            _ => {
                // Unknown or scripting function (#eval, #read, #panic, #sys, etc.)
                self.warn_unsupported(&format!("#{callee}(...)"), node);
            }
        }
        Ok(())
    }

    fn translate_table(
        &mut self,
        pos_args: &[&SyntaxNode],
        named_args: &[(&str, &SyntaxNode)],
        depth: usize,
    ) -> Result<(), StreamError> {
        self.check_depth(depth)?;
        let cols = named_args
            .iter()
            .find(|(k, _)| *k == "columns")
            .and_then(|(_, v)| parse_table_columns(v))
            .unwrap_or(1)
            .max(1);

        let aligns = self.arena.alloc_slice_copy(&vec![Align::Default; cols]);
        self.events
            .push(Event::Start(Tag::Table { aligns, attr: None }));

        // Separate optional `table.header(...)` from body cells
        let mut header_cells: Vec<&SyntaxNode> = Vec::new();
        let mut body_cells: Vec<&SyntaxNode> = Vec::new();
        for arg in pos_args {
            if arg.kind() == SyntaxKind::FuncCall
                && func_callee_name(arg).as_deref() == Some("table.header")
                && let Some(h_args) = arg.children().find(|c| c.kind() == SyntaxKind::Args)
            {
                header_cells.extend(positional_args(h_args));
            } else {
                body_cells.push(*arg);
            }
        }

        if !header_cells.is_empty() {
            self.events.push(Event::Start(Tag::TableHead));
            self.emit_table_rows(&header_cells, cols, true, depth + 1)?;
            self.events.push(Event::End(TagKind::TableHead));
        }

        self.events.push(Event::Start(Tag::TableBody));
        self.emit_table_rows(&body_cells, cols, false, depth + 1)?;
        self.events.push(Event::End(TagKind::TableBody));
        self.events.push(Event::End(TagKind::Table));
        Ok(())
    }

    fn emit_table_rows(
        &mut self,
        cells: &[&SyntaxNode],
        cols: usize,
        header: bool,
        depth: usize,
    ) -> Result<(), StreamError> {
        for chunk in cells.chunks(cols) {
            self.events.push(Event::Start(Tag::TableRow));
            for cell in chunk {
                self.events.push(Event::Start(Tag::TableCell {
                    align: Align::Default,
                    colspan: 1,
                    rowspan: 1,
                    header,
                }));
                self.events.push(Event::Start(Tag::Plain));
                if let Some(s) = extract_string_literal(cell) {
                    self.events.push(Event::Atom(Atom::Text(self.s(&s))));
                } else {
                    self.translate_inline(cell, depth + 1)?;
                }
                self.events.push(Event::End(TagKind::Plain));
                self.events.push(Event::End(TagKind::TableCell));
            }
            self.events.push(Event::End(TagKind::TableRow));
        }
        Ok(())
    }
}

fn is_block_kind(node: &SyntaxNode) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::Heading
            | SyntaxKind::ListItem
            | SyntaxKind::EnumItem
            | SyntaxKind::TermItem
            | SyntaxKind::Parbreak
    ) || (node.kind() == SyntaxKind::Raw && is_block_raw(node))
        || (node.kind() == SyntaxKind::Equation && is_display_equation(node))
}

fn is_block_raw(node: &SyntaxNode) -> bool {
    let mut delim_len = 0;
    for child in node.children() {
        if child.kind() == SyntaxKind::RawDelim {
            delim_len = delim_len.max(child.text().len());
        }
    }
    delim_len >= 3 || node.clone().into_text().contains('\n')
}

fn is_display_equation(node: &SyntaxNode) -> bool {
    // In Typst, `$ x $` (spaces immediately inside `$`) is a block/display equation.
    let children: Vec<&SyntaxNode> = node.children().collect();
    let has_leading_space = children
        .get(1)
        .is_some_and(|c| c.kind() == SyntaxKind::Space);
    let has_trailing_space = children.len() >= 2
        && children
            .get(children.len() - 2)
            .is_some_and(|c| c.kind() == SyntaxKind::Space);
    has_leading_space && has_trailing_space
}

fn extract_raw_parts(node: &SyntaxNode) -> (String, String) {
    let mut lang = String::new();
    let mut code = String::new();
    let mut first_line_trimmed = false;
    for child in node.children() {
        match child.kind() {
            SyntaxKind::RawDelim => {}
            SyntaxKind::RawLang => {
                lang = child.text().to_string();
            }
            SyntaxKind::RawTrimmed => {
                // Leading newline/indent trimmed by Typst raw lexer
                if !first_line_trimmed && child.text().contains('\n') {
                    first_line_trimmed = true;
                } else {
                    code.push_str(child.text());
                }
            }
            _ => {
                code.push_str(&child.clone().into_text());
            }
        }
    }
    (lang, code)
}

fn extract_ref_parts<'a>(node: &'a SyntaxNode) -> (&'a str, Option<&'a SyntaxNode>) {
    let mut target = "";
    let mut supplement = None;
    for child in node.children() {
        match child.kind() {
            SyntaxKind::RefMarker => {
                target = child.text().strip_prefix('@').unwrap_or(child.text());
            }
            SyntaxKind::ContentBlock => {
                supplement = Some(child);
            }
            _ => {}
        }
    }
    (target, supplement)
}

fn func_callee_name(node: &SyntaxNode) -> Option<String> {
    let first = node.children().next()?;
    match first.kind() {
        SyntaxKind::Ident => Some(first.text().to_string()),
        SyntaxKind::FieldAccess => {
            let parts: Vec<String> = first
                .children()
                .filter(|c| c.kind() == SyntaxKind::Ident)
                .map(|c| c.text().to_string())
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("."))
            }
        }
        _ => None,
    }
}

fn positional_args(args: &SyntaxNode) -> Vec<&SyntaxNode> {
    args.children()
        .filter(|c| {
            !matches!(
                c.kind(),
                SyntaxKind::LeftParen
                    | SyntaxKind::RightParen
                    | SyntaxKind::Comma
                    | SyntaxKind::Space
                    | SyntaxKind::Named
                    | SyntaxKind::LineComment
                    | SyntaxKind::BlockComment
            )
        })
        .collect()
}

fn named_args_list(args: &SyntaxNode) -> Vec<(&str, &SyntaxNode)> {
    let mut out = Vec::new();
    for child in args.children() {
        if child.kind() == SyntaxKind::Named {
            let mut key = None;
            let mut val = None;
            for sub in child.children() {
                match sub.kind() {
                    SyntaxKind::Ident if key.is_none() => key = Some(sub.text().as_str()),
                    SyntaxKind::Colon | SyntaxKind::Space => {}
                    _ => val = Some(sub),
                }
            }
            if let (Some(k), Some(v)) = (key, val) {
                out.push((k, v));
            }
        }
    }
    out
}

fn extract_string_literal(node: &SyntaxNode) -> Option<String> {
    if node.kind() != SyntaxKind::Str {
        return None;
    }
    let raw = node.text().as_str();
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    Some(
        inner
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
            .replace("\\n", "\n")
            .replace("\\t", "\t"),
    )
}

fn parse_table_columns(node: &SyntaxNode) -> Option<usize> {
    match node.kind() {
        SyntaxKind::Int => node.text().parse::<usize>().ok(),
        SyntaxKind::Array => {
            let count = node
                .children()
                .filter(|c| {
                    !matches!(
                        c.kind(),
                        SyntaxKind::LeftParen
                            | SyntaxKind::RightParen
                            | SyntaxKind::Comma
                            | SyntaxKind::Space
                    )
                })
                .count();
            Some(count.max(1))
        }
        _ => None,
    }
}

fn parse_enum_start(node: &SyntaxNode) -> u32 {
    for child in node.children() {
        if child.kind() == SyntaxKind::EnumMarker {
            let text = child.text().trim_end_matches('.');
            if let Ok(n) = text.parse::<u32>() {
                return n;
            }
        }
    }
    1
}

fn kind_label(kind: SyntaxKind) -> &'static str {
    match kind {
        SyntaxKind::LetBinding => "#let",
        SyntaxKind::SetRule => "#set",
        SyntaxKind::ShowRule => "#show",
        SyntaxKind::ModuleImport => "#import",
        SyntaxKind::ModuleInclude => "#include",
        SyntaxKind::ForLoop => "#for",
        SyntaxKind::WhileLoop => "#while",
        SyntaxKind::Conditional => "#if",
        SyntaxKind::Contextual => "#context",
        SyntaxKind::CodeBlock => "code block",
        _ => "code expression",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use wdconv_assets::AssetStore;
    use wdconv_core::{Limits, Report};

    fn with_typst(src: &str, check: impl FnOnce(ChapterMeta, Vec<Event<'_>>, &Report)) {
        let arena = Bump::new();
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: Path::new("."),
            base_dir: Path::new("."),
            limits: &limits,
            raw: RawPolicy::Strip,
            source: "test.typ",
        };
        let out = read_typst(&arena, src, &ctx);
        let meta = out.meta;
        let events: Vec<Event<'_>> = out
            .events
            .map(|r| r.expect("unexpected stream error"))
            .collect();
        // Verify stream is balanced via tree builder
        let mut it = read_typst(&arena, src, &ctx).events;
        build(&arena, std::iter::from_fn(|| it.next()), DEFAULT_MAX_DEPTH)
            .expect("typst stream must produce a balanced IR tree");
        check(meta, events, &report);
    }

    #[test]
    fn parses_headings_paragraphs_inline_and_lists() {
        let src = r#"= Chapter One <ch1>

Hello *world* and _typst_ with `inline` code.

- Bullet A
- Bullet B

+ Step 1
+ Step 2

/ Term: Definition text
"#;
        with_typst(src, |meta, events, report| {
            assert_eq!(meta.title.as_deref(), Some("Chapter One"));
            assert!(report.snapshot().is_empty());
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Heading { level: 1, attr: Some(a) }) if a.id == "ch1"
            )));
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Strong)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::Emphasis)))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Atom(Atom::Code { text: "inline", .. })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::List { start: None })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::List { start: Some(1) })))
            );
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::DefinitionList)))
            );
        });
    }

    #[test]
    fn parses_math_code_block_links_and_table() {
        let src = r#"Inline $x^2$ and display:

$ a + b = c $

```rust
fn main() {}
```

See #link("https://example.com")[Example] and https://rust-lang.org.

#table(
  columns: 2,
  [A], [B],
  [1], [2],
)
"#;
        with_typst(src, |_meta, events, report| {
            assert!(report.snapshot().is_empty());
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Math {
                    notation: MathNotation::Typst,
                    display: false,
                    source: "x^2"
                })
            )));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Math {
                    notation: MathNotation::Typst,
                    display: true,
                    source: "a + b = c"
                })
            )));
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Event::Start(Tag::CodeBlock { lang: "rust", .. })))
            );
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Link {
                    url: "https://example.com",
                    ..
                })
            )));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Start(Tag::Table { aligns, .. }) if aligns.len() == 2
            )));
        });
    }

    #[test]
    fn non_eval_blockade_emits_diagnostics_and_stays_balanced() {
        let src = r#"= Safe Title

#let x = 1 + 2
#set text(size: 12pt)
#show heading: it => it
#import "evil.typ": secret
#include "other.typ"
#for i in range(3) { [hi] }
#while true { }
#if true [yes] else [no]
#eval("1 + 1")
#read("/etc/passwd")
#unknown_macro("arg")

Safe trailing paragraph.
"#;
        with_typst(src, |meta, events, report| {
            assert_eq!(meta.title.as_deref(), Some("Safe Title"));
            let diags = report.snapshot();
            let eval_warns: Vec<_> = diags
                .iter()
                .filter(|d| d.code == "typst-eval-unsupported")
                .collect();
            assert!(
                eval_warns.len() >= 10,
                "expected diagnostics for all non-evaluated constructs, got {}",
                eval_warns.len()
            );
            assert!(eval_warns.iter().any(|d| d.message.contains("line ")));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Text(t)) if t.contains("Safe trailing paragraph")
            )));
            assert!(!events.iter().any(|e| matches!(
                e,
                Event::Atom(Atom::Text(t)) if t.contains("/etc/passwd")
            )));
        });
    }

    #[test]
    fn hostile_nesting_and_expansion_caps() {
        let mut src = String::from("ok");
        for _ in 0..40 {
            src = format!("#strong[{src}]");
        }
        let arena = Bump::new();
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits {
            max_nesting: 16,
            ..Limits::default()
        };
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: Path::new("."),
            base_dir: Path::new("."),
            limits: &limits,
            raw: RawPolicy::Strip,
            source: "deep.typ",
        };
        let out = read_typst(&arena, &src, &ctx);
        let errs: Vec<_> = out.events.filter_map(Result::err).collect();
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("nesting depth"));
    }

    #[test]
    fn unsafe_links_neutralized_and_images_confined_to_root() {
        let tmp = std::env::temp_dir().join(format!("wdconv-typst-sec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("book");
        std::fs::create_dir_all(&root).unwrap();
        // Minimal 1x1 PNG header bytes
        let png_path = root.join("ok.png");
        std::fs::write(&png_path, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
        let outside_path = tmp.join("secret.png");
        std::fs::write(&outside_path, b"\x89PNG\r\n\x1a\n").unwrap();

        let src = r#"#link("javascript:alert(1)")[bad]
#image("../secret.png", alt: "nope")
#image("ok.png", alt: "good")
#html.elem("script")
"#;
        let arena = Bump::new();
        let assets = AssetStore::new();
        let report = Report::new();
        let limits = Limits::default();
        let ctx = ReadCtx {
            assets: &assets,
            report: &report,
            root: &root,
            base_dir: &root,
            limits: &limits,
            raw: RawPolicy::Strip,
            source: "sec.typ",
        };
        let out = read_typst(&arena, src, &ctx);
        let events: Vec<_> = out.events.map(|r| r.unwrap()).collect();

        assert!(report.has_code("unsafe-url"));
        assert!(report.has_code("image-outside-root"));
        assert!(report.has_code("raw-html-stripped"));

        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Start(Tag::Link { url: "", .. })))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Start(Tag::Image { url: "", .. })))
        );
        assert!(events.iter().any(|e| matches!(
            e,
            Event::Start(Tag::Image { url, .. }) if url.starts_with("asset:")
        )));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
