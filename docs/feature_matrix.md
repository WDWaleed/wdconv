# `wdconv` Feature-Gap Matrix (Horizon 3)

> **Scope:** Authoritative capability and gap inventory for `wdconv` v2 (`horizon-3`), covering all Readers, Writers, Extensions, Filters, Language Bindings, and explicit Out-of-Scope non-goals (`MASTER_ROADMAP.md` §7).

---

## 1. Input Readers

| Format | Reader / Entry | Extensions | Status | Subset / Notes & Security Controls |
|:--|:--|:--|:--|:--|
| **Markdown** | `MarkdownReader` | `.md`, `.markdown`, `.mdown`, `.mkdn` | ✅ Full book subset | CommonMark + GFM (tables, task lists, strikethrough, footnotes), YAML frontmatter, Pandoc-style citations (`[@key]`), `{#id .class}` attributes, `$$` math, definition lists, sub/superscript. |
| **HTML / XHTML** | `HtmlReader` | `.html`, `.htm`, `.xhtml` | ✅ Full book subset | `html5ever` DOM parsing; script/event-handler stripping; URL allow-list (`http`, `https`, `mailto`, `tel`, fragments, relative). |
| **Typst** | `TypstReader` | `.typ`, `.typst` | ✅ Markup subset | Pure `typst-syntax` AST walk; **never evaluates** `#let`, `#import`, `#show`, or arbitrary code (R-5); supports headings, emphasis, lists, tables, math, code blocks, `#image`, `#link`, `#figure`. |
| **AsciiDoc** | `AsciiDocReader` | `.adoc`, `.asciidoc`, `.asc` | ✅ Book subset | Stateful parser with attributes, conditionals (`ifdef`/`ifndef`), and R-7 root-confined, cycle-checked, depth-capped (`16`) `include::` resolution (opt-in/opt-out via `wdconv.toml`). |
| **Jupyter Notebook** | `IpynbReader` | `.ipynb` (+ `{"cells"` sniff) | ✅ nbformat v4 | Markdown cells delegated to `MarkdownReader`; code cells + stream/error/display outputs; ANSI escape stripping; base64 image extraction with `ipynb_max_output_bytes` cap before decode (R-2); HTML gated by `RawPolicy` (`Strip` default). |
| **DOCX** | `read_docx` | `.docx` | ✅ Book subset | `word/document.xml` + relationships + embedded media; R-5/R-6 ZIP bomb & path traversal caps; OMML math → TeX/MathML. |
| **EPUB** | `read_epub` | `.epub` | ✅ Reverse-EPUB | OPF spine/metadata + XHTML chapters + `OEBPS/` assets; R-5/R-6 ZIP safety & `RawPolicy`. |
| **Pandoc JSON** | `wdconv-pandoc` | `.json` | ✅ Curated subset | Bidirectional IR ↔ `pandoc-types` JSON adapter for differential testing & interoperability; unsupported nodes emit explicit diagnostics. |

---

## 2. Output Writers

| Format | CLI `--to` | Writer | Streaming / Memory | Status & Compliance |
|:--|:--|:--|:--|:--|
| **EPUB 3.3** | `epub` (default) | `EpubWriter` | $O(\text{largest chapter})$ | ✅ EPUB 3.3 + `nav.xhtml` + OPF3; EPUBCheck 5.1.0 clean (`0/0/0`); deterministic `SOURCE_DATE_EPOCH`. |
| **Typst** | `typst` | `TypstWriter` | $O(\text{largest chapter})$ | ✅ Emits escaped Typst markup + asset references. |
| **PDF** | `pdf` (`--features pdf`) | `write_pdf` | Bounded ($\le 64\text{ MiB}$ for 5 ch) | ✅ In-process Typst compiler — no LaTeX/TeXLive required; deterministic timestamps; CJK/Arabic/Devanagari font support. |
| **Docsite (Multi-page HTML)** | `docsite` | `DocsiteWriter` | $O(\text{largest chapter})$ | ✅ Multi-page static site with sidebar TOC, search index, and syntax-highlighted code. |
| **Single-File HTML** | `single-html` | `SingleHtmlWriter` | Linear in book size | ✅ Self-contained HTML5 document with embedded TOC and CSS. |
| **Markdown** | `markdown` | `MarkdownWriter` | $O(\text{largest chapter})$ | ✅ Normalized GFM/Markdown output; lossy nodes tracked in `MARKDOWN_LOSSY_NODES`. |
| **DOCX** | `docx` | `DocxWriter` | Linear in `word/document.xml` | ✅ OOXML `.docx` with styles, tables, images, OMML equations, and footnotes. |
| **LaTeX** | `latex` | `LatexWriter` | $O(\text{largest chapter})$ | ✅ Escaped LaTeX with `amsmath`/tables/listings/bibliography hooks. |
| **Pandoc JSON** | `pandoc-json` | `wdconv-pandoc` | Per-chapter / book JSON | ✅ Emits `pandoc-types` JSON AST. |

---

## 3. Publishing Extensions & Pipeline Features

| Feature | Status | Details |
|:--|:--|:--|
| **Math Engine (`wdconv-academic`)** | ✅ Implemented | TeX → MathML Core (EPUB/HTML) and OMML (DOCX); 200/200 scientific formulas verified. |
| **Cross-References (`CrossRefMap`)** | ✅ Implemented | Whole-book index pass (`#sec:...`, `#fig:...`, `#tbl:...`, `#eq:...`) with deterministic numbering. |
| **CSL Citations & Bibliography** | ✅ Implemented | `hayagriva` + `citationberg` CSL engine; BibTeX/Hayagriva `.bib`/`.yaml` bibliography resolution. |
| **Syntax Highlighting** | ✅ Implemented | In-process `syntect` (`syn-*` CSS classes), 64 KB per-block cap. |
| **RTL & BiDi Support** | ✅ Implemented | Auto-detected from BCP-47 language tag (`ar`, `he`, `fa`, `ur`, etc.) or `--direction rtl`; `dir="rtl"` + `page-progression-direction="rtl"`. |
| **Split-Level Heading Splitting** | ✅ Implemented | `--split-level 1..6` splits single-file inputs into multi-chapter EPUB/docsite publications. |
| **Parallel Deterministic Build** | ✅ Implemented | `-j1` vs `-jN` byte-identical output verified across 100 randomized-delay runs (`v2_parallel`). |

---

## 4. Sandboxed Filters

| Runtime | Crate | Security & Sandbox Model | Status |
|:--|:--|:--|:--|
| **Lua 5.4** | `wdconv-lua` | `mlua` vendored Lua 5.4; **no** `io`/`os`/`package`/`debug`; 32 MiB memory cap; instruction/watchdog timeout + ReDoS pattern guard. | ✅ Implemented |
| **WebAssembly (WASM)** | `wdconv-wasm` + `wdconv-filter-sdk` | `wasmtime >= 50.0.2` (no WASI, no host FS/network); 32 MiB linear memory limit; fuel cap (`10_000_000`) + epoch watchdog (`2s`). | ✅ Implemented |

---

## 5. Language Bindings & C ABI

| Target | Crate / Package | API Surface | Safety / Concurrency | Status |
|:--|:--|:--|:--|:--|
| **Rust In-Memory** | `wdconv::v2` | `convert`, `convert_in_memory`, `MemoryChapter`, `MemoryProvider` | `#![forbid(unsafe_code)]` | ✅ Implemented |
| **C99 ABI** | `crates/wdconv-ffi` | `wdconv_convert`, `wdconv_convert_in_memory`, `wdconv_free_*`, `include/wdconv.h` (`cbindgen`) | Single isolated `ffi.rs` (`#![deny(unsafe_op_in_unsafe_fn)]`), `catch_unwind`, Miri/ASan CI | ✅ Implemented |
| **Python** | `bindings/python` (`pyo3` + `maturin`) | `convert(...)`, `convert_bytes(...)`, `WdconvError`, `wdconv.pyi` (`abi3-py39`) | `#![forbid(unsafe_code)]`; releases GIL (`py.allow_threads`) | ✅ Implemented |
| **Node.js / TS** | `bindings/node` (`napi-rs`) | `convert` / `convertSync`, `convertBytes` / `convertBytesSync`, `index.d.ts` | `#![forbid(unsafe_code)]`; async `Task` off libuv main thread | ✅ Implemented |

---

## 6. Explicit Out-of-Scope Non-Goals (`MASTER_ROADMAP.md` §7)

`wdconv` is a targeted, memory-bounded, deterministic publication compiler — **not** a full feature-parity clone of Pandoc. The following are explicitly out of scope for Horizons 1–3:

- **Input Readers:** LaTeX, Org-mode, reStructuredText (RST), MediaWiki, Textile, DocBook, Man, FB2, Muse, and full arbitrary Typst script evaluation (`#let`/`#import`/`#show`).
- **Output Writers:** ODT, RTF, PPTX, MediaWiki, Org-mode, RST, ConTeXt, and Beamer.
- **Templates & Custom Writers:** Pandoc custom template language (`$if(...)$`, `$for(...)$`) and Pandoc Lua *writers*.
- **Filter Compatibility:** Arbitrary Pandoc Lua/JSON filter compatibility beyond the curated `wdconv-lua` / `wdconv-wasm` IR element subset (`Spec 05 §3.1`), and full `pandoc-crossref` option-set parity.
