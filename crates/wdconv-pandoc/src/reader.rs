use crate::ast::Pandoc;
use crate::from_pandoc::pandoc_to_events;
use bumpalo::Bump;
use wdconv_ir::{ReadOutput, StreamError};
use wdconv_readers::{ReadCtx, Reader};

/// Reader for Pandoc AST JSON format.
#[derive(Debug, Default, Clone, Copy)]
pub struct PandocReader;

impl Reader for PandocReader {
    fn id(&self) -> &'static str {
        "pandoc-json"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pandoc.json", "pandoc-json", "pandoc", "json"]
    }

    fn sniff(&self, sample: &[u8]) -> bool {
        sample.windows(18).any(|w| w == b"pandoc-api-version")
    }

    fn read<'a>(&self, arena: &'a Bump, src: &'a str, ctx: &'a ReadCtx<'a>) -> ReadOutput<'a> {
        let doc: Pandoc = match serde_json::from_str(src) {
            Ok(d) => d,
            Err(e) => {
                ctx.report.warn(
                    "pandoc-parse-error",
                    ctx.source,
                    format!("invalid Pandoc JSON: {e}"),
                );
                let err = StreamError::new(format!("invalid Pandoc JSON: {e}"));
                return ReadOutput {
                    meta: Default::default(),
                    events: Box::new(std::iter::once(Err(err))),
                };
            }
        };

        let (meta, events) = pandoc_to_events(arena, &doc, ctx.report, ctx.source);
        ReadOutput {
            meta,
            events: Box::new(events.into_iter().map(Ok)),
        }
    }
}
