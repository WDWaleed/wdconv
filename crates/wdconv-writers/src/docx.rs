//! Streaming ECMA-376 (`.docx`) writer consuming IR event streams (M13).

use crate::provider::{BookPlan, ChapterProvider, WriteSeek, WriteSummary};
use std::collections::BTreeMap;
use std::io::Write;
use wdconv_assets::AssetStore;
use wdconv_core::text::{xml_attr, xml_text};
use wdconv_core::{Error, RawPolicy, Report, Result};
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
}

impl Default for DocxOptions {
    fn default() -> Self {
        Self {
            raw: RawPolicy::Strip,
            toc: false,
            modified: "1970-01-01T00:00:00Z".to_string(),
            jobs: 1,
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

/// Write a book as an ECMA-376 `.docx` archive to `sink`.
pub fn write_docx(
    _provider: &dyn ChapterProvider,
    plan: &BookPlan,
    assets: &AssetStore,
    _opts: &DocxOptions,
    _report: &Report,
    sink: &mut dyn WriteSeek,
) -> Result<WriteSummary> {
    if plan.chapters.is_empty() {
        return Err(Error::Write("no chapters to write".into()));
    }

    let mut zip = ZipWriter::new(sink);

    let rels = vec![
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

    let image_exts: BTreeMap<String, &'static str> = BTreeMap::new();
    let content_types = build_content_types(false, &image_exts);
    zip.start_file("[Content_Types].xml", deflated())
        .map_err(wz)?;
    zip.write_all(content_types.as_bytes()).map_err(wio)?;

    zip.start_file("_rels/.rels", deflated()).map_err(wz)?;
    zip.write_all(build_root_rels().as_bytes()).map_err(wio)?;

    zip.start_file("word/styles.xml", deflated()).map_err(wz)?;
    zip.write_all(build_styles_xml().as_bytes()).map_err(wio)?;

    zip.start_file("word/numbering.xml", deflated())
        .map_err(wz)?;
    zip.write_all(
        b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
          <w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>\n",
    )
    .map_err(wio)?;

    zip.start_file("word/_rels/document.xml.rels", deflated())
        .map_err(wz)?;
    zip.write_all(build_document_rels(&rels).as_bytes())
        .map_err(wio)?;

    zip.start_file("word/document.xml", deflated())
        .map_err(wz)?;
    let title = xml_text(&plan.meta.title);
    let doc_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
                     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                     xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
                     xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
                     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                     xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\n\
         <w:body>\n\
         <w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t>{title}</w:t></w:r></w:p>\n\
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
