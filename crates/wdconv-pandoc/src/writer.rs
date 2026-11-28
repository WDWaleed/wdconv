use crate::ast::{Block, DEFAULT_API_VERSION, Pandoc, PandocMetaValue};
use crate::to_pandoc::IrToPandoc;
use std::collections::BTreeMap;
use wdconv_assets::AssetStore;
use wdconv_core::{Error, Report, Result};
use wdconv_writers::{BookPlan, ChapterProvider, WriteSeek, WriteSummary, Writer};

/// Writer for Pandoc AST JSON format.
#[derive(Debug, Default, Clone, Copy)]
pub struct PandocWriter;

impl Writer for PandocWriter {
    fn id(&self) -> &'static str {
        "pandoc-json"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pandoc.json", "pandoc-json", "pandoc", "json"]
    }

    fn write(
        &self,
        provider: &dyn ChapterProvider,
        plan: &BookPlan,
        assets: &AssetStore,
        report: &Report,
        sink: &mut dyn WriteSeek,
    ) -> Result<WriteSummary> {
        let _ = assets;
        let mut all_blocks: Vec<Block> = Vec::new();
        let mut meta = BTreeMap::new();

        if !plan.meta.title.is_empty() {
            meta.insert(
                "title".to_string(),
                PandocMetaValue::MetaString(plan.meta.title.clone()),
            );
        }
        if !plan.meta.language.is_empty() {
            meta.insert(
                "lang".to_string(),
                PandocMetaValue::MetaString(plan.meta.language.clone()),
            );
        }
        if !plan.meta.authors.is_empty() {
            let authors: Vec<PandocMetaValue> = plan
                .meta
                .authors
                .iter()
                .map(|a| PandocMetaValue::MetaString(a.clone()))
                .collect();
            meta.insert("author".to_string(), PandocMetaValue::MetaList(authors));
        }

        let mut chapters_count = 0;
        for entry in &plan.chapters {
            provider.with_chapter(entry, &mut |out| {
                chapters_count += 1;
                let source = entry.source.display().to_string();
                let mut conv = IrToPandoc::new(report, &source);
                let chapter_pandoc = conv.convert_events(
                    out.events,
                    out.meta.title.as_deref(),
                    out.meta.language.as_deref(),
                )?;
                all_blocks.extend(chapter_pandoc.blocks);
                Ok(())
            })?;
        }

        let pandoc = Pandoc {
            api_version: DEFAULT_API_VERSION.to_vec(),
            meta,
            blocks: all_blocks,
        };

        let json_bytes = serde_json::to_vec_pretty(&pandoc)
            .map_err(|e| Error::Write(format!("serialization error: {e}")))?;

        sink.write_all(&json_bytes)
            .map_err(|e| Error::Write(format!("write error: {e}")))?;
        sink.flush()
            .map_err(|e| Error::Write(format!("flush error: {e}")))?;

        Ok(WriteSummary {
            chapters: chapters_count,
            assets: 0,
            bytes: json_bytes.len() as u64,
        })
    }
}
