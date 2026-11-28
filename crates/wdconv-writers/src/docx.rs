//! Streaming ECMA-376 (`.docx`) writer consuming IR event streams (M13).

use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::sync::Arc;
use wdconv_academic::crossref::CrossRefMap;
use wdconv_assets::{AssetData, AssetStore, media_type_for_ext, strip_scheme};
use wdconv_core::text::{humanize, url_has_scheme, url_is_safe, xml_attr, xml_text};
use wdconv_core::{Error, RawPolicy, Report, Result};
use wdconv_ir::{Align, Atom, Event, MathNotation, QuoteKind, Tag, TagKind};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

/// Options for the ECMA-376 `.docx` writer.
#[derive(Debug, Clone)]
pub struct DocxOptions {
    /// Policy for raw HTML/XML content found in sources.
    pub raw: RawPolicy,
    /// Include a table of contents / title block at the top.
    pub toc: bool,
    /// `dcterms:modified` timestamp (`YYYY-MM-DDThh:mm:ssZ`).
    pub modified: String,
    /// Number of parallel parse workers (0 = auto, 1 = sequential).
    pub jobs: usize,
    /// M20: pre-computed cross-chapter reference index.
    pub crossref: Option<Arc<CrossRefMap>>,
}

impl Default for DocxOptions {
    fn default() -> Self {
        Self {
            raw: RawPolicy::Strip,
            toc: false,
            modified: "1970-01-01T00:00:00Z".to_string(),
            jobs: 1,
            crossref: None,
        }
    }
}

fn wz(e: zip::result::ZipError) -> Error {
    Error::Write(format!("zip: {e}"))
}

fn wio(e: std::io::Error) -> Error {
    Error::Write(e.to_string())
}

fn fixed_time() -> DateTime {
    DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).expect("valid DOS date")
}

fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(fixed_time())
}

#[allow(dead_code)]
fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(fixed_time())
}

/// Relationship entry for `word/_rels/document.xml.rels`.
#[derive(Debug, Clone)]
struct DocRel {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

/// Render `[Content_Types].xml` for the ECMA-376 package.
fn build_content_types(has_footnotes: bool, image_exts: &BTreeMap<String, &'static str>) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n",
    );
    for (ext, mime) in image_exts {
        out.push_str(&format!(
            "<Default Extension=\"{}\" ContentType=\"{}\"/>\n",
            xml_attr(ext),
            xml_attr(mime)
        ));
    }
    out.push_str(
        "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\n\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\n\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\n",
    );
    if has_footnotes {
        out.push_str(
            "<Override PartName=\"/word/footnotes.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml\"/>\n",
        );
    }
    out.push_str("</Types>\n");
    out
}

/// Render `_rels/.rels` pointing to `word/document.xml`.
fn build_root_rels() -> &'static str {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\n\
     </Relationships>\n"
}

/// Render `word/_rels/document.xml.rels`.
fn build_document_rels(rels: &[DocRel]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n",
    );
    for r in rels {
        if r.external {
            out.push_str(&format!(
                "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\" TargetMode=\"External\"/>\n",
                xml_attr(&r.id),
                xml_attr(&r.rel_type),
                xml_attr(&r.target)
            ));
        } else {
            out.push_str(&format!(
                "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"/>\n",
                xml_attr(&r.id),
                xml_attr(&r.rel_type),
                xml_attr(&r.target)
            ));
        }
    }
    out.push_str("</Relationships>\n");
    out
}

/// Render `word/styles.xml` with Normal, Heading1..Heading6, CodeChar, CodeBlock, Quote, Hyperlink, Footnote styles.
fn build_styles_xml() -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n\
         <w:docDefaults>\n\
           <w:rPrDefault><w:rPr>\n\
             <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Calibri\"/>\n\
             <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/>\n\
           </w:rPr></w:rPrDefault>\n\
           <w:pPrDefault><w:pPr>\n\
             <w:spacing w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/>\n\
           </w:pPr></w:pPrDefault>\n\
         </w:docDefaults>\n\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\n\
           <w:name w:val=\"Normal\"/>\n\
         </w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"Title\">\n\
           <w:name w:val=\"Title\"/>\n\
           <w:basedOn w:val=\"Normal\"/>\n\
           <w:pPr><w:spacing w:before=\"240\" w:after=\"120\"/></w:pPr>\n\
           <w:rPr><w:b/><w:sz w:val=\"56\"/><w:szCs w:val=\"56\"/></w:rPr>\n\
         </w:style>\n",
    );

    let heading_sizes = [40, 34, 28, 24, 22, 20];
    for (idx, sz) in heading_sizes.iter().enumerate() {
        let level = idx + 1;
        out.push_str(&format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\">\n\
               <w:name w:val=\"heading {level}\"/>\n\
               <w:basedOn w:val=\"Normal\"/>\n\
               <w:next w:val=\"Normal\"/>\n\
               <w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"80\"/><w:outlineLvl w:val=\"{idx}\"/></w:pPr>\n\
               <w:rPr><w:b/><w:sz w:val=\"{sz}\"/><w:szCs w:val=\"{sz}\"/></w:rPr>\n\
             </w:style>\n"
        ));
    }

    out.push_str(
        "<w:style w:type=\"paragraph\" w:styleId=\"Quote\">\n\
           <w:name w:val=\"Quote\"/>\n\
           <w:basedOn w:val=\"Normal\"/>\n\
           <w:pPr><w:ind w:left=\"720\"/><w:pBdr><w:left w:val=\"single\" w:sz=\"12\" w:space=\"12\" w:color=\"888888\"/></w:pBdr></w:pPr>\n\
           <w:rPr><w:i/></w:rPr>\n\
         </w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"CodeBlock\">\n\
           <w:name w:val=\"CodeBlock\"/>\n\
           <w:basedOn w:val=\"Normal\"/>\n\
           <w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F4F4\"/><w:spacing w:before=\"80\" w:after=\"80\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>\n\
           <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr>\n\
         </w:style>\n\
         <w:style w:type=\"character\" w:styleId=\"CodeChar\">\n\
           <w:name w:val=\"CodeChar\"/>\n\
           <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr>\n\
         </w:style>\n\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\">\n\
           <w:name w:val=\"Hyperlink\"/>\n\
           <w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr>\n\
         </w:style>\n\
         <w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\">\n\
           <w:name w:val=\"footnote text\"/>\n\
           <w:basedOn w:val=\"Normal\"/>\n\
           <w:rPr><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr>\n\
         </w:style>\n\
         <w:style w:type=\"character\" w:styleId=\"FootnoteReference\">\n\
           <w:name w:val=\"footnote reference\"/>\n\
           <w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr>\n\
         </w:style>\n\
         </w:styles>\n",
    );
    out
}

/// Render `word/numbering.xml` with bullet (numId=1), decimal (numId=2), and custom start overrides.
fn build_numbering_xml(start_overrides: &[(u32, u32)]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n",
    );

    // abstractNum 0: bullet list
    out.push_str("<w:abstractNum w:abstractNumId=\"0\">\n");
    let bullets = ["\u{2022}", "o", "\u{25AA}"];
    for ilvl in 0..9 {
        let indent = 720 * (ilvl + 1);
        let glyph = bullets[ilvl % bullets.len()];
        out.push_str(&format!(
            "<w:lvl w:ilvl=\"{ilvl}\">\n\
               <w:start w:val=\"1\"/>\n\
               <w:numFmt w:val=\"bullet\"/>\n\
               <w:lvlText w:val=\"{glyph}\"/>\n\
               <w:lvlJc w:val=\"left\"/>\n\
               <w:pPr><w:ind w:left=\"{indent}\" w:hanging=\"360\"/></w:pPr>\n\
             </w:lvl>\n"
        ));
    }
    out.push_str("</w:abstractNum>\n");

    // abstractNum 1: decimal list
    out.push_str("<w:abstractNum w:abstractNumId=\"1\">\n");
    for ilvl in 0..9 {
        let indent = 720 * (ilvl + 1);
        let lvl_num = ilvl + 1;
        out.push_str(&format!(
            "<w:lvl w:ilvl=\"{ilvl}\">\n\
               <w:start w:val=\"1\"/>\n\
               <w:numFmt w:val=\"decimal\"/>\n\
               <w:lvlText w:val=\"%{lvl_num}.\"/>\n\
               <w:lvlJc w:val=\"left\"/>\n\
               <w:pPr><w:ind w:left=\"{indent}\" w:hanging=\"360\"/></w:pPr>\n\
             </w:lvl>\n"
        ));
    }
    out.push_str("</w:abstractNum>\n");

    out.push_str(
        "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\n\
         <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\n",
    );
    for &(num_id, start) in start_overrides {
        out.push_str(&format!(
            "<w:num w:numId=\"{num_id}\"><w:abstractNumId w:val=\"1\"/>\
             <w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride>\
             </w:num>\n"
        ));
    }
    out.push_str("</w:numbering>\n");
    out
}

/// Collected footnote entry for `word/footnotes.xml`.
struct FootnoteEntry {
    id: u32,
    body: String,
}

/// Render `word/footnotes.xml` with separator, continuationSeparator, and collected footnotes.
fn build_footnotes_xml(footnotes: &[FootnoteEntry]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:footnotes xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
                      xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                      xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">\n\
         <w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>\n\
         <w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>\n",
    );
    for fn_entry in footnotes {
        let body = if fn_entry.body.trim().is_empty() {
            "<w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr></w:p>\n".to_string()
        } else {
            fn_entry.body.clone()
        };
        out.push_str(&format!(
            "<w:footnote w:id=\"{}\">\n{body}</w:footnote>\n",
            fn_entry.id
        ));
    }
    out.push_str("</w:footnotes>\n");
    out
}

/// Inline formatting state tracked across nested IR inline tags.
#[derive(Debug, Default, Clone, Copy)]
struct InlineStyle {
    bold: u32,
    italic: u32,
    underline: u32,
    strike: u32,
    sup: u32,
    sub: u32,
    small_caps: u32,
    hyperlink: u32,
}

impl InlineStyle {
    fn write_rpr(&self, out: &mut String, is_code: bool) {
        let has_any = is_code
            || self.bold > 0
            || self.italic > 0
            || self.underline > 0
            || self.strike > 0
            || self.sup > 0
            || self.sub > 0
            || self.small_caps > 0
            || self.hyperlink > 0;
        if !has_any {
            return;
        }
        out.push_str("<w:rPr>");
        if is_code {
            out.push_str("<w:rStyle w:val=\"CodeChar\"/>");
        } else if self.hyperlink > 0 {
            out.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
        }
        if self.bold > 0 {
            out.push_str("<w:b/>");
        }
        if self.italic > 0 {
            out.push_str("<w:i/>");
        }
        if self.underline > 0 {
            out.push_str("<w:u w:val=\"single\"/>");
        }
        if self.strike > 0 {
            out.push_str("<w:strike/>");
        }
        if self.sup > 0 {
            out.push_str("<w:vertAlign w:val=\"superscript\"/>");
        } else if self.sub > 0 {
            out.push_str("<w:vertAlign w:val=\"subscript\"/>");
        }
        if self.small_caps > 0 {
            out.push_str("<w:smallCaps/>");
        }
        out.push_str("</w:rPr>");
    }
}

struct ImgAccum {
    url: String,
    title: String,
    alt: String,
}

/// Streaming OOXML body renderer for a single chapter into `word/document.xml`.
struct DocxChapterRenderer<'a> {
    body: &'a mut String,
    rels: &'a mut Vec<DocRel>,
    next_rel_id: &'a mut usize,
    numbering_overrides: &'a mut Vec<(u32, u32)>,
    next_num_id: &'a mut u32,
    footnotes: &'a mut Vec<FootnoteEntry>,
    next_footnote_id: &'a mut u32,
    chapter_footnote_ids: HashMap<String, u32>,
    active_footnote: Option<(u32, String)>,
    media_rels: &'a mut BTreeMap<String, String>,
    image_exts: &'a mut BTreeMap<String, &'static str>,
    next_doc_pr_id: &'a mut usize,
    assets: &'a AssetStore,
    report: &'a Report,
    source: &'a str,
    raw: RawPolicy,
    style: InlineStyle,
    in_para: bool,
    implicit_para: bool,
    in_code_block: bool,
    quote_depth: usize,
    def_depth: usize,
    in_caption: bool,
    list_stack: Vec<u32>,
    pending_list_num: Option<(u32, usize)>,
    pending_task_prefix: Option<&'static str>,
    in_table_head: bool,
    in_table_cell: bool,
    table_aligns: Vec<Align>,
    table_col: usize,
    cell_had_para: bool,
    cell_align: Align,
    cell_header: bool,
    open_hyperlinks: Vec<bool>,
    quote_kinds: Vec<QuoteKind>,
    img: Option<ImgAccum>,
    stack: Vec<TagKind>,
}

impl<'a> DocxChapterRenderer<'a> {
    fn out_buf(&mut self) -> &mut String {
        if let Some((_, ref mut fb)) = self.active_footnote {
            fb
        } else {
            self.body
        }
    }

    fn push_xml(&mut self, s: &str) {
        self.out_buf().push_str(s);
    }

    fn alloc_footnote_id(&mut self, label: &str) -> u32 {
        if let Some(&id) = self.chapter_footnote_ids.get(label) {
            return id;
        }
        let id = *self.next_footnote_id;
        *self.next_footnote_id += 1;
        self.chapter_footnote_ids.insert(label.to_string(), id);
        id
    }

    fn open_para(&mut self, p_style: Option<&str>, extra_ppr: Option<&str>) {
        if self.in_para {
            self.close_para();
        }
        if self.in_table_cell {
            self.cell_had_para = true;
        }
        self.push_xml("<w:p>");
        let effective_style = p_style.or(if self.active_footnote.is_some() {
            Some("FootnoteText")
        } else if self.quote_depth > 0 {
            Some("Quote")
        } else {
            None
        });
        let list_pr = self.pending_list_num.take();
        let jc = match self.cell_align {
            Align::Left => Some("left"),
            Align::Center => Some("center"),
            Align::Right => Some("right"),
            Align::Default => None,
        };
        if effective_style.is_some()
            || extra_ppr.is_some()
            || self.def_depth > 0
            || list_pr.is_some()
            || jc.is_some()
        {
            self.push_xml("<w:pPr>");
            if let Some(st) = effective_style {
                self.push_xml(&format!("<w:pStyle w:val=\"{}\"/>", xml_attr(st)));
            }
            if let Some((num_id, ilvl)) = list_pr {
                self.push_xml(&format!(
                    "<w:numPr><w:ilvl w:val=\"{ilvl}\"/><w:numId w:val=\"{num_id}\"/></w:numPr>"
                ));
            }
            if let Some(align_val) = jc {
                self.push_xml(&format!("<w:jc w:val=\"{align_val}\"/>"));
            }
            if self.def_depth > 0 && effective_style.is_none() {
                self.push_xml("<w:ind w:left=\"720\"/>");
            }
            if let Some(ex) = extra_ppr {
                self.push_xml(ex);
            }
            self.push_xml("</w:pPr>");
        }
        self.in_para = true;
        self.implicit_para = false;
        if let Some(prefix) = self.pending_task_prefix.take() {
            self.emit_run(prefix, false);
        }
    }

    fn close_para(&mut self) {
        if self.in_para {
            self.push_xml("</w:p>\n");
            self.in_para = false;
            self.implicit_para = false;
        }
    }

    fn ensure_para(&mut self) {
        if !self.in_para {
            self.open_para(None, None);
            self.implicit_para = true;
        }
    }

    fn emit_run(&mut self, text: &str, is_code: bool) {
        self.ensure_para();
        let mut rpr = String::new();
        self.style.write_rpr(&mut rpr, is_code);
        self.push_xml("<w:r>");
        self.push_xml(&rpr);
        self.push_xml("<w:t xml:space=\"preserve\">");
        self.push_xml(&xml_text(text));
        self.push_xml("</w:t></w:r>");
    }

    fn add_external_rel(&mut self, rel_type: &str, target: &str) -> String {
        let id = format!("rId{}", *self.next_rel_id);
        *self.next_rel_id += 1;
        self.rels.push(DocRel {
            id: id.clone(),
            rel_type: rel_type.to_string(),
            target: target.to_string(),
            external: true,
        });
        id
    }

    fn start(&mut self, tag: Tag<'_>) -> Result<()> {
        let kind = tag.kind();
        self.stack.push(kind);

        if self.img.is_some() {
            return Ok(());
        }

        match tag {
            Tag::Paragraph | Tag::Plain => {
                if !self.in_para {
                    self.open_para(None, None);
                }
            }
            Tag::Heading { level, .. } => {
                let l = level.clamp(1, 6);
                let st = format!("Heading{l}");
                self.open_para(Some(&st), None);
            }
            Tag::BlockQuote | Tag::Callout(_) => {
                self.close_para();
                self.quote_depth += 1;
            }
            Tag::CodeBlock { .. } => {
                self.in_code_block = true;
                self.open_para(Some("CodeBlock"), None);
            }
            Tag::List { start } => {
                self.close_para();
                let num_id = match start {
                    None => 1,
                    Some(1) => 2,
                    Some(n) => {
                        let id = *self.next_num_id;
                        *self.next_num_id += 1;
                        self.numbering_overrides.push((id, n));
                        id
                    }
                };
                self.list_stack.push(num_id);
            }
            Tag::ListItem { checked } => {
                self.close_para();
                let ilvl = self.list_stack.len().saturating_sub(1).min(8);
                let num_id = self.list_stack.last().copied().unwrap_or(1);
                self.pending_list_num = Some((num_id, ilvl));
                self.pending_task_prefix =
                    checked.map(|c| if c { "\u{2611} " } else { "\u{2610} " });
            }
            Tag::Table { aligns, .. } => {
                self.close_para();
                self.table_aligns = aligns.to_vec();
                self.table_col = 0;
                self.push_xml(
                    "<w:tbl><w:tblPr><w:tblBorders>\
                     <w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
                     <w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
                     <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
                     <w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
                     <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
                     <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
                     </w:tblBorders></w:tblPr>\n",
                );
            }
            Tag::TableHead => {
                self.in_table_head = true;
            }
            Tag::TableRow => {
                self.table_col = 0;
                self.push_xml("<w:tr>");
                if self.in_table_head {
                    self.push_xml("<w:trPr><w:tblHeader/></w:trPr>");
                }
            }
            Tag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            } => {
                let effective_align = if align != Align::Default {
                    align
                } else {
                    self.table_aligns
                        .get(self.table_col)
                        .copied()
                        .unwrap_or(Align::Default)
                };
                self.table_col += colspan.max(1) as usize;
                self.in_table_cell = true;
                self.cell_had_para = false;
                self.cell_align = effective_align;
                self.cell_header = header;
                if header {
                    self.style.bold += 1;
                }
                self.push_xml("<w:tc>");
                if colspan > 1 || rowspan > 1 || header {
                    self.push_xml("<w:tcPr>");
                    if colspan > 1 {
                        self.body
                            .push_str(&format!("<w:gridSpan w:val=\"{colspan}\"/>"));
                    }
                    if rowspan > 1 {
                        self.push_xml("<w:vMerge w:val=\"restart\"/>");
                    }
                    if header {
                        self.push_xml(
                            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"EDEDED\"/>",
                        );
                    }
                    self.push_xml("</w:tcPr>");
                }
            }
            Tag::DefinitionList => {
                self.close_para();
            }
            Tag::DefinitionTerm => {
                self.open_para(None, None);
                self.style.bold += 1;
            }
            Tag::DefinitionDef => {
                self.close_para();
                self.def_depth += 1;
            }
            Tag::LineBlock => {
                self.close_para();
            }
            Tag::Line => {
                self.open_para(None, None);
            }
            Tag::Caption => {
                self.in_caption = true;
                self.style.italic += 1;
                self.open_para(None, None);
            }
            Tag::FootnoteDefinition { label } => {
                self.close_para();
                let id = self.alloc_footnote_id(label);
                self.active_footnote = Some((id, String::new()));
                self.open_para(Some("FootnoteText"), None);
                self.push_xml(
                    "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r>\
                     <w:r><w:t xml:space=\"preserve\"> </w:t></w:r>",
                );
            }
            Tag::Emphasis => self.style.italic += 1,
            Tag::Strong => self.style.bold += 1,
            Tag::Strikethrough => self.style.strike += 1,
            Tag::Superscript => self.style.sup += 1,
            Tag::Subscript => self.style.sub += 1,
            Tag::Underline => self.style.underline += 1,
            Tag::SmallCaps => self.style.small_caps += 1,
            Tag::Quoted(q) => {
                self.quote_kinds.push(q);
                match q {
                    QuoteKind::Double => self.emit_run("\u{201C}", false),
                    QuoteKind::Single => self.emit_run("\u{2018}", false),
                }
            }
            Tag::Link { url, .. } => {
                self.ensure_para();
                let u = url.trim();
                if u.is_empty() || !url_is_safe(u) {
                    if !u.is_empty() {
                        self.report.warn(
                            "unsafe-link-stripped",
                            self.source,
                            format!("unsafe link scheme stripped in DOCX: {u}"),
                        );
                    }
                    self.open_hyperlinks.push(false);
                } else if let Some(frag) = u.strip_prefix('#') {
                    self.style.hyperlink += 1;
                    self.push_xml(&format!("<w:hyperlink w:anchor=\"{}\">", xml_attr(frag)));
                    self.open_hyperlinks.push(true);
                } else if url_has_scheme(u) {
                    self.style.hyperlink += 1;
                    let rid = self.add_external_rel(
                        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                        u,
                    );
                    self.body
                        .push_str(&format!("<w:hyperlink r:id=\"{}\">", xml_attr(&rid)));
                    self.open_hyperlinks.push(true);
                } else {
                    // Relative internal link without fragment: render text cleanly
                    self.open_hyperlinks.push(false);
                }
            }
            Tag::Image { url, title, .. } => {
                self.img = Some(ImgAccum {
                    url: url.to_string(),
                    title: title.to_string(),
                    alt: String::new(),
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, kind: TagKind) -> Result<()> {
        let popped = self
            .stack
            .pop()
            .ok_or_else(|| Error::Write("unbalanced stream: End without Start".into()))?;
        if popped != kind {
            return Err(Error::Write(format!(
                "unbalanced stream: expected End({popped:?}), found End({kind:?})"
            )));
        }

        if kind == TagKind::Image {
            if let Some(img) = self.img.take() {
                if let Some(asset_name) = strip_scheme(&img.url) {
                    if let Some(asset) = self
                        .assets
                        .list()
                        .into_iter()
                        .find(|a| a.name == asset_name)
                    {
                        let rid = if let Some(existing) = self.media_rels.get(asset_name) {
                            existing.clone()
                        } else {
                            let id = format!("rId{}", *self.next_rel_id);
                            *self.next_rel_id += 1;
                            self.rels.push(DocRel {
                                id: id.clone(),
                                rel_type: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image".into(),
                                target: format!("media/{}", asset.name),
                                external: false,
                            });
                            if let Some((_, ext)) = asset.name.rsplit_once('.') {
                                let ext_l = ext.to_ascii_lowercase();
                                if let Some(mime) = media_type_for_ext(&ext_l) {
                                    self.image_exts.insert(ext_l, mime);
                                }
                            }
                            self.media_rels.insert(asset_name.to_string(), id.clone());
                            id
                        };
                        let doc_pr_id = *self.next_doc_pr_id;
                        *self.next_doc_pr_id += 1;
                        let alt_attr = xml_attr(&img.alt);
                        let descr_attr = if img.title.is_empty() {
                            alt_attr.clone()
                        } else {
                            xml_attr(&img.title)
                        };
                        let name_attr = xml_attr(&asset.name);
                        self.ensure_para();
                        self.push_xml(&format!(
                            "<w:r><w:drawing>\
                             <wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
                             <wp:extent cx=\"3657600\" cy=\"2743200\"/>\
                             <wp:docPr id=\"{doc_pr_id}\" name=\"{alt_attr}\" descr=\"{descr_attr}\"/>\
                             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
                             <pic:pic><pic:nvPicPr><pic:cNvPr id=\"0\" name=\"{name_attr}\"/><pic:cNvPicPr/></pic:nvPicPr>\
                             <pic:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
                             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"3657600\" cy=\"2743200\"/></a:xfrm>\
                             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
                             </pic:pic></a:graphicData></a:graphic>\
                             </wp:inline></w:drawing></w:r>"
                        ));
                    } else if !img.alt.is_empty() {
                        self.emit_run(&format!("[Image: {}]", img.alt), false);
                    }
                } else {
                    if !img.url.is_empty() && !url_is_safe(&img.url) {
                        self.report.warn(
                            "unsafe-image-url",
                            self.source,
                            format!("unsafe image URL stripped in DOCX: {}", img.url),
                        );
                    }
                    if !img.alt.is_empty() {
                        self.emit_run(&format!("[Image: {}]", img.alt), false);
                    }
                }
            }
            return Ok(());
        }
        if self.img.is_some() {
            return Ok(());
        }

        match kind {
            TagKind::Paragraph | TagKind::Plain | TagKind::Heading | TagKind::Line => {
                self.close_para();
            }
            TagKind::BlockQuote | TagKind::Callout => {
                self.close_para();
                self.quote_depth = self.quote_depth.saturating_sub(1);
            }
            TagKind::CodeBlock => {
                self.close_para();
                self.in_code_block = false;
            }
            TagKind::List => {
                self.close_para();
                self.list_stack.pop();
            }
            TagKind::ListItem => {
                self.close_para();
                self.pending_list_num = None;
                self.pending_task_prefix = None;
            }
            TagKind::Table => {
                self.push_xml("</w:tbl>\n");
            }
            TagKind::TableHead => {
                self.in_table_head = false;
            }
            TagKind::TableRow => {
                self.push_xml("</w:tr>\n");
            }
            TagKind::TableCell => {
                self.close_para();
                if self.cell_header {
                    self.style.bold = self.style.bold.saturating_sub(1);
                }
                if !self.cell_had_para {
                    self.push_xml("<w:p/>");
                }
                self.push_xml("</w:tc>");
                self.in_table_cell = false;
                self.cell_align = Align::Default;
                self.cell_header = false;
            }
            TagKind::DefinitionTerm => {
                self.style.bold = self.style.bold.saturating_sub(1);
                self.close_para();
            }
            TagKind::DefinitionDef => {
                self.close_para();
                self.def_depth = self.def_depth.saturating_sub(1);
            }
            TagKind::Caption => {
                self.style.italic = self.style.italic.saturating_sub(1);
                self.close_para();
                self.in_caption = false;
            }
            TagKind::FootnoteDefinition => {
                self.close_para();
                if let Some((id, body)) = self.active_footnote.take() {
                    self.footnotes.push(FootnoteEntry { id, body });
                }
            }
            TagKind::Emphasis => self.style.italic = self.style.italic.saturating_sub(1),
            TagKind::Strong => self.style.bold = self.style.bold.saturating_sub(1),
            TagKind::Strikethrough => self.style.strike = self.style.strike.saturating_sub(1),
            TagKind::Superscript => self.style.sup = self.style.sup.saturating_sub(1),
            TagKind::Subscript => self.style.sub = self.style.sub.saturating_sub(1),
            TagKind::Underline => self.style.underline = self.style.underline.saturating_sub(1),
            TagKind::SmallCaps => {
                self.style.small_caps = self.style.small_caps.saturating_sub(1);
            }
            TagKind::Quoted => {
                if let Some(q) = self.quote_kinds.pop() {
                    match q {
                        QuoteKind::Double => self.emit_run("\u{201D}", false),
                        QuoteKind::Single => self.emit_run("\u{2019}", false),
                    }
                }
            }
            TagKind::Link => {
                if let Some(true) = self.open_hyperlinks.pop() {
                    self.push_xml("</w:hyperlink>");
                    self.style.hyperlink = self.style.hyperlink.saturating_sub(1);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn atom(&mut self, a: Atom<'_>) -> Result<()> {
        if let Some(img) = self.img.as_mut() {
            match a {
                Atom::Text(t) => img.alt.push_str(t),
                Atom::Code { text, .. } => img.alt.push_str(text),
                Atom::SoftBreak | Atom::HardBreak => img.alt.push(' '),
                _ => {}
            }
            return Ok(());
        }

        match a {
            Atom::Text(t) => {
                if self.in_code_block {
                    let mut lines = t.split('\n').peekable();
                    while let Some(line) = lines.next() {
                        if !line.is_empty() {
                            self.emit_run(line, false);
                        }
                        if lines.peek().is_some() {
                            self.ensure_para();
                            self.push_xml("<w:r><w:br/></w:r>");
                        }
                    }
                } else {
                    self.emit_run(t, false);
                }
            }
            Atom::Code { text, .. } => {
                self.emit_run(text, true);
            }
            Atom::SoftBreak => {
                if self.in_code_block {
                    self.ensure_para();
                    self.push_xml("<w:r><w:br/></w:r>");
                } else {
                    self.emit_run(" ", false);
                }
            }
            Atom::HardBreak => {
                self.ensure_para();
                self.push_xml("<w:r><w:br/></w:r>");
            }
            Atom::Rule => {
                self.close_para();
                self.push_xml(
                    "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"auto\"/></w:pBdr></w:pPr></w:p>\n",
                );
            }
            Atom::RawInline { format, text } | Atom::RawBlock { format, text } => match self.raw {
                RawPolicy::Strip => {
                    self.report.warn(
                        "raw-dropped",
                        self.source,
                        format!("raw {format} content dropped"),
                    );
                }
                RawPolicy::Escape | RawPolicy::Allow => {
                    self.emit_run(text, false);
                }
            },
            Atom::Citation(c) => {
                self.emit_run(&format!("[{}]", c.key), false);
            }
            Atom::Math {
                display,
                source,
                notation,
            } => {
                if notation == MathNotation::Latex {
                    match wdconv_academic::math::latex_to_omml(source, display) {
                        Ok(omml) => {
                            self.ensure_para();
                            self.push_xml(&omml);
                        }
                        Err(_) => {
                            self.report.warn(
                                "math-unsupported",
                                self.source,
                                format!("unsupported LaTeX math: {source}"),
                            );
                            self.emit_run(source, true);
                        }
                    }
                } else {
                    self.emit_run(source, true);
                }
            }
            Atom::FootnoteReference(label) => {
                let id = self.alloc_footnote_id(label);
                self.ensure_para();
                self.push_xml(&format!(
                    "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/></w:r>"
                ));
            }
        }
        Ok(())
    }
}

/// Write a book as an ECMA-376 `.docx` archive to `sink`.
pub fn write_docx(
    provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    opts: &DocxOptions,
    report: &Report,
    sink: &mut dyn WriteSeek,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }

    let mut rels = vec![
        DocRel {
            id: "rId1".into(),
            rel_type: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles"
                .into(),
            target: "styles.xml".into(),
            external: false,
        },
        DocRel {
            id: "rId2".into(),
            rel_type:
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering"
                    .into(),
            target: "numbering.xml".into(),
            external: false,
        },
    ];
    let mut next_rel_id: usize = 3;
    let mut numbering_overrides: Vec<(u32, u32)> = Vec::new();
    let mut next_num_id: u32 = 3;
    let mut footnotes: Vec<FootnoteEntry> = Vec::new();
    let mut next_footnote_id: u32 = 1;
    let mut media_rels: BTreeMap<String, String> = BTreeMap::new();
    let mut image_exts: BTreeMap<String, &'static str> = BTreeMap::new();
    let mut next_doc_pr_id: usize = 1;

    let mut doc_body = String::with_capacity(64 * 1024);
    if !plan.meta.title.trim().is_empty() {
        doc_body.push_str(&format!(
            "<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>\n",
            xml_text(&plan.meta.title)
        ));
    }

    for (idx, entry) in plan.chapters.iter().enumerate() {
        if idx > 0 {
            doc_body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n");
        }
        let source = entry.source.display().to_string();
        let _ = humanize(&entry.stem);
        provider.with_chapter(entry, &mut |out| {
            let mut renderer = DocxChapterRenderer {
                body: &mut doc_body,
                rels: &mut rels,
                next_rel_id: &mut next_rel_id,
                numbering_overrides: &mut numbering_overrides,
                next_num_id: &mut next_num_id,
                footnotes: &mut footnotes,
                next_footnote_id: &mut next_footnote_id,
                chapter_footnote_ids: HashMap::new(),
                active_footnote: None,
                media_rels: &mut media_rels,
                image_exts: &mut image_exts,
                next_doc_pr_id: &mut next_doc_pr_id,
                assets,
                report,
                source: &source,
                raw: opts.raw,
                style: InlineStyle::default(),
                in_para: false,
                implicit_para: false,
                in_code_block: false,
                quote_depth: 0,
                def_depth: 0,
                in_caption: false,
                list_stack: Vec::new(),
                pending_list_num: None,
                pending_task_prefix: None,
                in_table_head: false,
                in_table_cell: false,
                table_aligns: Vec::new(),
                table_col: 0,
                cell_had_para: false,
                cell_align: Align::Default,
                cell_header: false,
                open_hyperlinks: Vec::new(),
                quote_kinds: Vec::new(),
                img: None,
                stack: Vec::new(),
            };
            for ev in out.events {
                match ev.map_err(|e| Error::Read {
                    source_name: source.clone(),
                    message: e.message,
                })? {
                    Event::Start(t) => renderer.start(t)?,
                    Event::End(k) => renderer.end(k)?,
                    Event::Atom(a) => renderer.atom(a)?,
                }
            }
            renderer.close_para();
            if !renderer.stack.is_empty() {
                return Err(Error::Read {
                    source_name: source.clone(),
                    message: "event stream ended with unclosed elements".into(),
                });
            }
            Ok(())
        })?;
    }

    let has_footnotes = !footnotes.is_empty();
    if has_footnotes {
        let id = format!("rId{next_rel_id}");
        rels.push(DocRel {
            id,
            rel_type:
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes"
                    .into(),
            target: "footnotes.xml".into(),
            external: false,
        });
    }

    let mut zip = ZipWriter::new(sink);

    let content_types = build_content_types(has_footnotes, &image_exts);
    zip.start_file("[Content_Types].xml", deflated())
        .map_err(wz)?;
    zip.write_all(content_types.as_bytes()).map_err(wio)?;

    zip.start_file("_rels/.rels", deflated()).map_err(wz)?;
    zip.write_all(build_root_rels().as_bytes()).map_err(wio)?;

    zip.start_file("word/styles.xml", deflated()).map_err(wz)?;
    zip.write_all(build_styles_xml().as_bytes()).map_err(wio)?;

    zip.start_file("word/numbering.xml", deflated())
        .map_err(wz)?;
    zip.write_all(build_numbering_xml(&numbering_overrides).as_bytes())
        .map_err(wio)?;

    if has_footnotes {
        zip.start_file("word/footnotes.xml", deflated())
            .map_err(wz)?;
        zip.write_all(build_footnotes_xml(&footnotes).as_bytes())
            .map_err(wio)?;
    }

    let mut media_buf = vec![0u8; 64 * 1024];
    for a in assets.list() {
        if !media_rels.contains_key(&a.name) {
            continue;
        }
        let opts_a = if a.media_type == "image/svg+xml" {
            deflated()
        } else {
            stored()
        };
        zip.start_file(format!("word/media/{}", a.name), opts_a)
            .map_err(wz)?;
        let mut r: Box<dyn Read> = match &a.data {
            AssetData::File(_) | AssetData::Bytes(_) => AssetStore::open(&a)?,
        };
        loop {
            let n = r.read(&mut media_buf).map_err(wio)?;
            if n == 0 {
                break;
            }
            zip.write_all(&media_buf[..n]).map_err(wio)?;
        }
    }

    zip.start_file("word/_rels/document.xml.rels", deflated())
        .map_err(wz)?;
    zip.write_all(build_document_rels(&rels).as_bytes())
        .map_err(wio)?;

    zip.start_file("word/document.xml", deflated())
        .map_err(wz)?;
    let doc_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
                     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                     xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
                     xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
                     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                     xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\n\
         <w:body>\n\
         {doc_body}\
         <w:sectPr/>\n\
         </w:body>\n\
         </w:document>\n"
    );
    zip.write_all(doc_xml.as_bytes()).map_err(wio)?;

    let out_sink = zip.finish().map_err(wz)?;
    let bytes = out_sink.stream_position().unwrap_or(0);

    Ok(WriteSummary {
        chapters: plan.chapters.len(),
        assets: assets.list().len(),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::path::PathBuf;
    use wdconv_core::{ChapterEntry, Metadata};
    use wdconv_ir::{ChapterMeta, Event, ReadOutput, Tag, TagKind};

    struct DummyProvider;
    impl ChapterProvider for DummyProvider {
        fn with_chapter(
            &self,
            _entry: &ChapterEntry,
            f: &mut dyn FnMut(ReadOutput<'_>) -> Result<()>,
        ) -> Result<()> {
            let events = [
                Ok(Event::Start(Tag::Paragraph)),
                Ok(Event::End(TagKind::Paragraph)),
            ];
            f(ReadOutput {
                meta: ChapterMeta::default(),
                events: Box::new(events.into_iter()),
            })
        }
    }

    #[test]
    fn scaffold_produces_valid_ecma376_zip() {
        let plan = BookPlan {
            meta: Metadata {
                title: "Test Book".into(),
                ..Default::default()
            },
            chapters: vec![ChapterEntry {
                source: PathBuf::from("ch1.md"),
                dirs: vec![],
                stem: "ch1".into(),
                index: 0,
                byte_range: None,
            }],
        };
        let assets = AssetStore::new();
        let report = Report::new();
        let mut buf = Cursor::new(Vec::new());
        let summary = write_docx(
            &DummyProvider,
            &plan,
            &assets,
            &DocxOptions::default(),
            &report,
            &mut buf,
        )
        .unwrap();
        assert_eq!(summary.chapters, 1);

        buf.set_position(0);
        let mut z = zip::ZipArchive::new(buf).unwrap();
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/styles.xml",
            "word/numbering.xml",
            "word/_rels/document.xml.rels",
            "word/document.xml",
        ] {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut s).unwrap();
            let mut r = quick_xml::Reader::from_str(&s);
            r.config_mut().check_end_names = true;
            while !matches!(r.read_event().unwrap(), quick_xml::events::Event::Eof) {}
        }
    }
}
