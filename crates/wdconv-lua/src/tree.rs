//! Zero-JSON bidirectional mapping between `wdconv_ir::Document<'a>` and Lua 5.4 tables.

use bumpalo::Bump;
use bumpalo::collections::Vec as BVec;
use mlua::{Lua, Table, Value};
use wdconv_ir::{
    Align, Attr, CalloutKind, CitationData, CitationMode, DEFAULT_MAX_DEPTH, Document, Item,
    MathNotation, Node, QuoteKind, Tag, make_attr,
};

use crate::LuaFilterError;

/// In-process filter trait operating directly on `wdconv_ir::Document<'a>` in the chapter arena.
pub trait Filter {
    fn name(&self) -> &str;
    fn apply<'a>(&self, arena: &'a Bump, doc: &mut Document<'a>) -> Result<(), LuaFilterError>;
}

/// Register the `pandoc` constructor namespace (`pandoc.Str`, `pandoc.Para`, `pandoc.Attr`, etc.)
/// into the sandboxed Lua VM so standard Pandoc-compatible filters work out of the box.
pub fn register_pandoc_helpers(lua: &Lua) -> Result<(), LuaFilterError> {
    let pandoc = lua.create_table()?;

    pandoc.set(
        "Attr",
        lua.create_function(
            |lua, (id, classes, attrs): (Option<String>, Option<Table>, Option<Table>)| {
                let t = lua.create_table()?;
                t.set("identifier", id.unwrap_or_default())?;
                t.set(
                    "classes",
                    classes.unwrap_or_else(|| lua.create_table().unwrap()),
                )?;
                t.set(
                    "attributes",
                    attrs.unwrap_or_else(|| lua.create_table().unwrap()),
                )?;
                Ok(t)
            },
        )?,
    )?;

    pandoc.set(
        "Str",
        lua.create_function(|lua, text: String| {
            let t = lua.create_table()?;
            t.set("t", "Str")?;
            t.set("text", text)?;
            Ok(t)
        })?,
    )?;

    pandoc.set(
        "SoftBreak",
        lua.create_function(|lua, ()| {
            let t = lua.create_table()?;
            t.set("t", "SoftBreak")?;
            Ok(t)
        })?,
    )?;

    pandoc.set(
        "LineBreak",
        lua.create_function(|lua, ()| {
            let t = lua.create_table()?;
            t.set("t", "LineBreak")?;
            Ok(t)
        })?,
    )?;

    pandoc.set(
        "HorizontalRule",
        lua.create_function(|lua, ()| {
            let t = lua.create_table()?;
            t.set("t", "HorizontalRule")?;
            Ok(t)
        })?,
    )?;

    for tag in [
        "Para",
        "Plain",
        "BlockQuote",
        "Emph",
        "Strong",
        "Strikeout",
        "Superscript",
        "Subscript",
        "Underline",
        "SmallCaps",
        "BulletList",
        "ListItem",
    ] {
        let tag_name = tag.to_string();
        pandoc.set(
            tag,
            lua.create_function(move |lua, content: Option<Value>| {
                let t = lua.create_table()?;
                t.set("t", tag_name.as_str())?;
                let c = match content {
                    Some(Value::Table(tbl)) => tbl,
                    _ => lua.create_table()?,
                };
                t.set("content", c)?;
                Ok(t)
            })?,
        )?;
    }

    pandoc.set(
        "Header",
        lua.create_function(
            |lua, (level, content, attr): (u8, Option<Value>, Option<Table>)| {
                let t = lua.create_table()?;
                t.set("t", "Header")?;
                t.set("level", level)?;
                let c = match content {
                    Some(Value::Table(tbl)) => tbl,
                    _ => lua.create_table()?,
                };
                t.set("content", c)?;
                apply_attr_arg(&t, attr)?;
                Ok(t)
            },
        )?,
    )?;

    pandoc.set(
        "Code",
        lua.create_function(|lua, (text, attr): (String, Option<Table>)| {
            let t = lua.create_table()?;
            t.set("t", "Code")?;
            t.set("text", text)?;
            apply_attr_arg(&t, attr)?;
            Ok(t)
        })?,
    )?;

    pandoc.set(
        "CodeBlock",
        lua.create_function(|lua, (text, attr): (String, Option<Table>)| {
            let t = lua.create_table()?;
            t.set("t", "CodeBlock")?;
            t.set("text", text)?;
            t.set("lang", "")?;
            apply_attr_arg(&t, attr)?;
            Ok(t)
        })?,
    )?;

    pandoc.set(
        "Link",
        lua.create_function(
            |lua,
             (content, target, title, attr): (
                Option<Value>,
                String,
                Option<String>,
                Option<Table>,
            )| {
                let t = lua.create_table()?;
                t.set("t", "Link")?;
                let c = match content {
                    Some(Value::Table(tbl)) => tbl,
                    _ => lua.create_table()?,
                };
                t.set("content", c)?;
                t.set("target", target)?;
                t.set("title", title.unwrap_or_default())?;
                apply_attr_arg(&t, attr)?;
                Ok(t)
            },
        )?,
    )?;

    pandoc.set(
        "Image",
        lua.create_function(
            |lua,
             (content, src, title, attr): (
                Option<Value>,
                String,
                Option<String>,
                Option<Table>,
            )| {
                let t = lua.create_table()?;
                t.set("t", "Image")?;
                let c = match content {
                    Some(Value::Table(tbl)) => tbl,
                    _ => lua.create_table()?,
                };
                t.set("content", c)?;
                t.set("src", src)?;
                t.set("title", title.unwrap_or_default())?;
                apply_attr_arg(&t, attr)?;
                Ok(t)
            },
        )?,
    )?;

    for container in ["Span", "Div"] {
        let tag_name = container.to_string();
        pandoc.set(
            container,
            lua.create_function(
                move |lua, (content, attr): (Option<Value>, Option<Table>)| {
                    let t = lua.create_table()?;
                    t.set("t", tag_name.as_str())?;
                    let c = match content {
                        Some(Value::Table(tbl)) => tbl,
                        _ => lua.create_table()?,
                    };
                    t.set("content", c)?;
                    apply_attr_arg(&t, attr)?;
                    Ok(t)
                },
            )?,
        )?;
    }

    pandoc.set(
        "RawInline",
        lua.create_function(|lua, (format, text): (String, String)| {
            let t = lua.create_table()?;
            t.set("t", "RawInline")?;
            t.set("format", format)?;
            t.set("text", text)?;
            Ok(t)
        })?,
    )?;

    pandoc.set(
        "RawBlock",
        lua.create_function(|lua, (format, text): (String, String)| {
            let t = lua.create_table()?;
            t.set("t", "RawBlock")?;
            t.set("format", format)?;
            t.set("text", text)?;
            Ok(t)
        })?,
    )?;

    lua.globals().set("pandoc", pandoc)?;
    Ok(())
}

fn apply_attr_arg(target: &Table, attr: Option<Table>) -> mlua::Result<()> {
    if let Some(a) = attr {
        if let Ok(id) = a.get::<String>("identifier") {
            target.set("identifier", id)?;
        }
        if let Ok(classes) = a.get::<Table>("classes") {
            target.set("classes", classes)?;
        }
        if let Ok(attrs) = a.get::<Table>("attributes") {
            target.set("attributes", attrs)?;
        }
    }
    Ok(())
}

fn attr_to_lua(lua: &Lua, tbl: &Table, attr: Attr<'_>) -> mlua::Result<()> {
    let classes = lua.create_table()?;
    let attrs = lua.create_table()?;
    if let Some(a) = attr {
        tbl.set("identifier", a.id)?;
        for (i, c) in a.classes.iter().enumerate() {
            classes.raw_set(i + 1, *c)?;
        }
        for (k, v) in a.kvs {
            attrs.set(*k, *v)?;
        }
    } else {
        tbl.set("identifier", "")?;
    }
    tbl.set("classes", classes)?;
    tbl.set("attributes", attrs)?;
    Ok(())
}

fn lua_to_attr<'a>(arena: &'a Bump, tbl: &Table) -> mlua::Result<Attr<'a>> {
    let id: String = tbl.get("identifier").unwrap_or_default();
    let mut classes_vec: Vec<String> = Vec::new();
    if let Ok(classes) = tbl.get::<Table>("classes") {
        for pair in classes.sequence_values::<String>() {
            classes_vec.push(pair?);
        }
    }
    let mut kvs_vec: Vec<(String, String)> = Vec::new();
    if let Ok(attrs) = tbl.get::<Table>("attributes") {
        for pair in attrs.pairs::<String, String>() {
            let (k, v) = pair?;
            kvs_vec.push((k, v));
        }
    }
    let class_refs: Vec<&str> = classes_vec.iter().map(String::as_str).collect();
    let kv_refs: Vec<(&str, &str)> = kvs_vec
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    Ok(make_attr(arena, &id, &class_refs, &kv_refs))
}

/// Convert an IR [`Node`] to a Lua table.
pub fn node_to_lua<'a>(lua: &Lua, node: &Node<'a>) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let tag_name = node_tag_name(node);
    t.set("t", tag_name)?;

    match node.item {
        Item::Tag(tag) => {
            match tag {
                Tag::Heading { level, attr } => {
                    t.set("level", level)?;
                    attr_to_lua(lua, &t, attr)?;
                }
                Tag::CodeBlock { lang, attr } => {
                    t.set("lang", lang)?;
                    let mut text = String::new();
                    node.plain_text(&mut text);
                    t.set("text", text)?;
                    attr_to_lua(lua, &t, attr)?;
                }
                Tag::List { start } => {
                    if let Some(s) = start {
                        t.set("start", s)?;
                    }
                }
                Tag::ListItem { checked } => {
                    if let Some(c) = checked {
                        t.set("checked", c)?;
                    }
                }
                Tag::Table { attr, .. } => {
                    attr_to_lua(lua, &t, attr)?;
                }
                Tag::Div { attr } | Tag::Figure { attr } | Tag::Span { attr } => {
                    attr_to_lua(lua, &t, attr)?;
                }
                Tag::Link { url, title, attr } => {
                    t.set("target", url)?;
                    t.set("title", title)?;
                    attr_to_lua(lua, &t, attr)?;
                }
                Tag::Image { url, title, attr } => {
                    t.set("src", url)?;
                    t.set("title", title)?;
                    attr_to_lua(lua, &t, attr)?;
                }
                Tag::Quoted(q) => {
                    t.set(
                        "quotetype",
                        match q {
                            QuoteKind::Single => "SingleQuote",
                            QuoteKind::Double => "DoubleQuote",
                        },
                    )?;
                }
                Tag::Callout(c) => {
                    t.set("kind", format!("{c:?}"))?;
                }
                Tag::FootnoteDefinition { label } => {
                    t.set("label", label)?;
                }
                Tag::TableCell {
                    align,
                    colspan,
                    rowspan,
                    header,
                } => {
                    t.set("align", format!("{align:?}"))?;
                    t.set("colspan", colspan)?;
                    t.set("rowspan", rowspan)?;
                    t.set("header", header)?;
                }
                Tag::Paragraph
                | Tag::Plain
                | Tag::BlockQuote
                | Tag::DefinitionList
                | Tag::DefinitionTerm
                | Tag::DefinitionDef
                | Tag::LineBlock
                | Tag::Line
                | Tag::TableHead
                | Tag::TableBody
                | Tag::TableFoot
                | Tag::TableRow
                | Tag::Caption
                | Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Superscript
                | Tag::Subscript
                | Tag::Underline
                | Tag::SmallCaps
                | Tag::Ruby
                | Tag::RubyText
                | Tag::CiteCluster => {}
            }
            let children = lua.create_table()?;
            for (i, child) in node.children.iter().enumerate() {
                children.raw_set(i + 1, node_to_lua(lua, child)?)?;
            }
            t.set("content", children)?;
        }
        Item::Atom(atom) => match atom {
            wdconv_ir::Atom::Text(s) => {
                t.set("text", s)?;
            }
            wdconv_ir::Atom::Code { text, attr } => {
                t.set("text", text)?;
                attr_to_lua(lua, &t, attr)?;
            }
            wdconv_ir::Atom::Math {
                notation,
                display,
                source,
            } => {
                t.set(
                    "mathtype",
                    if display { "DisplayMath" } else { "InlineMath" },
                )?;
                t.set("notation", format!("{notation:?}"))?;
                t.set("text", source)?;
            }
            wdconv_ir::Atom::RawInline { format, text }
            | wdconv_ir::Atom::RawBlock { format, text } => {
                t.set("format", format)?;
                t.set("text", text)?;
            }
            wdconv_ir::Atom::FootnoteReference(label) => {
                t.set("label", label)?;
            }
            wdconv_ir::Atom::Citation(c) => {
                t.set("key", c.key)?;
                t.set("prefix", c.prefix)?;
                t.set("suffix", c.suffix)?;
                t.set("locator", c.locator)?;
                t.set("mode", format!("{:?}", c.mode))?;
            }
            wdconv_ir::Atom::SoftBreak | wdconv_ir::Atom::HardBreak | wdconv_ir::Atom::Rule => {}
        },
    }

    Ok(t)
}

/// Convert a Lua table back into an arena-allocated IR [`Node<'a>`].
pub fn lua_to_node<'a>(arena: &'a Bump, tbl: &Table) -> mlua::Result<Node<'a>> {
    let tag_name: String = tbl.get("t")?;
    let mut children: BVec<'a, Node<'a>> = BVec::new_in(arena);

    if let Ok(content) = tbl.get::<Table>("content") {
        for val in content.sequence_values::<Table>() {
            children.push(lua_to_node(arena, &val?)?);
        }
    }

    let item = match tag_name.as_str() {
        "Para" => Item::Tag(Tag::Paragraph),
        "Plain" => Item::Tag(Tag::Plain),
        "Header" => {
            let level: u8 = tbl.get("level").unwrap_or(1);
            let attr = lua_to_attr(arena, tbl)?;
            Item::Tag(Tag::Heading { level, attr })
        }
        "BlockQuote" => Item::Tag(Tag::BlockQuote),
        "CodeBlock" => {
            let lang: String = tbl.get("lang").unwrap_or_default();
            let text: String = tbl.get("text").unwrap_or_default();
            let attr = lua_to_attr(arena, tbl)?;
            children.clear();
            if !text.is_empty() {
                children.push(Node {
                    item: Item::Atom(wdconv_ir::Atom::Text(arena.alloc_str(&text))),
                    children: BVec::new_in(arena),
                });
            }
            Item::Tag(Tag::CodeBlock {
                lang: arena.alloc_str(&lang),
                attr,
            })
        }
        "BulletList" => Item::Tag(Tag::List { start: None }),
        "OrderedList" => {
            let start: u32 = tbl.get("start").unwrap_or(1);
            Item::Tag(Tag::List { start: Some(start) })
        }
        "ListItem" => {
            let checked: Option<bool> = tbl.get("checked").ok();
            Item::Tag(Tag::ListItem { checked })
        }
        "DefinitionList" => Item::Tag(Tag::DefinitionList),
        "DefinitionTerm" => Item::Tag(Tag::DefinitionTerm),
        "DefinitionDef" => Item::Tag(Tag::DefinitionDef),
        "LineBlock" => Item::Tag(Tag::LineBlock),
        "Line" => Item::Tag(Tag::Line),
        "Table" => {
            let attr = lua_to_attr(arena, tbl)?;
            let aligns = arena.alloc_slice_copy(&[Align::Default]);
            Item::Tag(Tag::Table { aligns, attr })
        }
        "TableHead" => Item::Tag(Tag::TableHead),
        "TableBody" => Item::Tag(Tag::TableBody),
        "TableFoot" => Item::Tag(Tag::TableFoot),
        "TableRow" => Item::Tag(Tag::TableRow),
        "TableCell" => {
            let align_str: String = tbl.get("align").unwrap_or_else(|_| "Default".into());
            let align = match align_str.as_str() {
                "Left" => Align::Left,
                "Center" => Align::Center,
                "Right" => Align::Right,
                _ => Align::Default,
            };
            let colspan: u32 = tbl.get("colspan").unwrap_or(1);
            let rowspan: u32 = tbl.get("rowspan").unwrap_or(1);
            let header: bool = tbl.get("header").unwrap_or(false);
            Item::Tag(Tag::TableCell {
                align,
                colspan,
                rowspan,
                header,
            })
        }
        "Caption" => Item::Tag(Tag::Caption),
        "Div" => {
            let attr = lua_to_attr(arena, tbl)?;
            Item::Tag(Tag::Div { attr })
        }
        "Figure" => {
            let attr = lua_to_attr(arena, tbl)?;
            Item::Tag(Tag::Figure { attr })
        }
        "Callout" => {
            let kind_str: String = tbl.get("kind").unwrap_or_else(|_| "Note".into());
            let kind = match kind_str.as_str() {
                "Tip" => CalloutKind::Tip,
                "Important" => CalloutKind::Important,
                "Warning" => CalloutKind::Warning,
                "Caution" => CalloutKind::Caution,
                _ => CalloutKind::Note,
            };
            Item::Tag(Tag::Callout(kind))
        }
        "FootnoteDefinition" => {
            let label: String = tbl.get("label").unwrap_or_default();
            Item::Tag(Tag::FootnoteDefinition {
                label: arena.alloc_str(&label),
            })
        }
        "Emph" => Item::Tag(Tag::Emphasis),
        "Strong" => Item::Tag(Tag::Strong),
        "Strikeout" => Item::Tag(Tag::Strikethrough),
        "Superscript" => Item::Tag(Tag::Superscript),
        "Subscript" => Item::Tag(Tag::Subscript),
        "Underline" => Item::Tag(Tag::Underline),
        "SmallCaps" => Item::Tag(Tag::SmallCaps),
        "Link" => {
            let url: String = tbl
                .get("target")
                .or_else(|_| tbl.get("url"))
                .unwrap_or_default();
            let title: String = tbl.get("title").unwrap_or_default();
            let attr = lua_to_attr(arena, tbl)?;
            Item::Tag(Tag::Link {
                url: arena.alloc_str(&url),
                title: arena.alloc_str(&title),
                attr,
            })
        }
        "Image" => {
            let url: String = tbl
                .get("src")
                .or_else(|_| tbl.get("url"))
                .unwrap_or_default();
            let title: String = tbl.get("title").unwrap_or_default();
            let attr = lua_to_attr(arena, tbl)?;
            Item::Tag(Tag::Image {
                url: arena.alloc_str(&url),
                title: arena.alloc_str(&title),
                attr,
            })
        }
        "Span" => {
            let attr = lua_to_attr(arena, tbl)?;
            Item::Tag(Tag::Span { attr })
        }
        "Quoted" => {
            let qt: String = tbl
                .get("quotetype")
                .unwrap_or_else(|_| "DoubleQuote".into());
            let kind = if qt == "SingleQuote" {
                QuoteKind::Single
            } else {
                QuoteKind::Double
            };
            Item::Tag(Tag::Quoted(kind))
        }
        "Ruby" => Item::Tag(Tag::Ruby),
        "RubyText" => Item::Tag(Tag::RubyText),
        "CiteCluster" => Item::Tag(Tag::CiteCluster),
        "Str" => {
            let text: String = tbl.get("text").unwrap_or_default();
            Item::Atom(wdconv_ir::Atom::Text(arena.alloc_str(&text)))
        }
        "Code" => {
            let text: String = tbl.get("text").unwrap_or_default();
            let attr = lua_to_attr(arena, tbl)?;
            Item::Atom(wdconv_ir::Atom::Code {
                text: arena.alloc_str(&text),
                attr,
            })
        }
        "SoftBreak" => Item::Atom(wdconv_ir::Atom::SoftBreak),
        "LineBreak" => Item::Atom(wdconv_ir::Atom::HardBreak),
        "HorizontalRule" => Item::Atom(wdconv_ir::Atom::Rule),
        "Math" => {
            let mt: String = tbl.get("mathtype").unwrap_or_else(|_| "InlineMath".into());
            let display = mt == "DisplayMath";
            let text: String = tbl.get("text").unwrap_or_default();
            let not_str: String = tbl.get("notation").unwrap_or_else(|_| "Latex".into());
            let notation = match not_str.as_str() {
                "Typst" => MathNotation::Typst,
                "AsciiMath" => MathNotation::AsciiMath,
                "MathMl" => MathNotation::MathMl,
                _ => MathNotation::Latex,
            };
            Item::Atom(wdconv_ir::Atom::Math {
                notation,
                display,
                source: arena.alloc_str(&text),
            })
        }
        "RawInline" => {
            let format: String = tbl.get("format").unwrap_or_default();
            let text: String = tbl.get("text").unwrap_or_default();
            Item::Atom(wdconv_ir::Atom::RawInline {
                format: arena.alloc_str(&format),
                text: arena.alloc_str(&text),
            })
        }
        "RawBlock" => {
            let format: String = tbl.get("format").unwrap_or_default();
            let text: String = tbl.get("text").unwrap_or_default();
            Item::Atom(wdconv_ir::Atom::RawBlock {
                format: arena.alloc_str(&format),
                text: arena.alloc_str(&text),
            })
        }
        "FootnoteReference" => {
            let label: String = tbl.get("label").unwrap_or_default();
            Item::Atom(wdconv_ir::Atom::FootnoteReference(arena.alloc_str(&label)))
        }
        "Citation" => {
            let key: String = tbl.get("key").unwrap_or_default();
            let prefix: String = tbl.get("prefix").unwrap_or_default();
            let suffix: String = tbl.get("suffix").unwrap_or_default();
            let locator: String = tbl.get("locator").unwrap_or_default();
            let mode_str: String = tbl.get("mode").unwrap_or_else(|_| "Normal".into());
            let mode = match mode_str.as_str() {
                "SuppressAuthor" => CitationMode::SuppressAuthor,
                "AuthorOnly" => CitationMode::AuthorOnly,
                _ => CitationMode::Normal,
            };
            let data = arena.alloc(CitationData {
                key: arena.alloc_str(&key),
                prefix: arena.alloc_str(&prefix),
                suffix: arena.alloc_str(&suffix),
                locator: arena.alloc_str(&locator),
                mode,
            });
            Item::Atom(wdconv_ir::Atom::Citation(data))
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "unknown IR node type `{other}`"
            )));
        }
    };

    Ok(Node { item, children })
}

fn node_tag_name(node: &Node<'_>) -> &'static str {
    match node.item {
        Item::Tag(tag) => match tag {
            Tag::Paragraph => "Para",
            Tag::Plain => "Plain",
            Tag::Heading { .. } => "Header",
            Tag::BlockQuote => "BlockQuote",
            Tag::Callout(_) => "Callout",
            Tag::CodeBlock { .. } => "CodeBlock",
            Tag::List { start: None } => "BulletList",
            Tag::List { start: Some(_) } => "OrderedList",
            Tag::ListItem { .. } => "ListItem",
            Tag::DefinitionList => "DefinitionList",
            Tag::DefinitionTerm => "DefinitionTerm",
            Tag::DefinitionDef => "DefinitionDef",
            Tag::LineBlock => "LineBlock",
            Tag::Line => "Line",
            Tag::Table { .. } => "Table",
            Tag::TableHead => "TableHead",
            Tag::TableBody => "TableBody",
            Tag::TableFoot => "TableFoot",
            Tag::TableRow => "TableRow",
            Tag::TableCell { .. } => "TableCell",
            Tag::Caption => "Caption",
            Tag::Div { .. } => "Div",
            Tag::Figure { .. } => "Figure",
            Tag::FootnoteDefinition { .. } => "FootnoteDefinition",
            Tag::Emphasis => "Emph",
            Tag::Strong => "Strong",
            Tag::Strikethrough => "Strikeout",
            Tag::Superscript => "Superscript",
            Tag::Subscript => "Subscript",
            Tag::Underline => "Underline",
            Tag::SmallCaps => "SmallCaps",
            Tag::Link { .. } => "Link",
            Tag::Image { .. } => "Image",
            Tag::Span { .. } => "Span",
            Tag::Quoted(_) => "Quoted",
            Tag::Ruby => "Ruby",
            Tag::RubyText => "RubyText",
            Tag::CiteCluster => "CiteCluster",
        },
        Item::Atom(atom) => match atom {
            wdconv_ir::Atom::Text(_) => "Str",
            wdconv_ir::Atom::Code { .. } => "Code",
            wdconv_ir::Atom::SoftBreak => "SoftBreak",
            wdconv_ir::Atom::HardBreak => "LineBreak",
            wdconv_ir::Atom::Rule => "HorizontalRule",
            wdconv_ir::Atom::Math { .. } => "Math",
            wdconv_ir::Atom::RawInline { .. } => "RawInline",
            wdconv_ir::Atom::RawBlock { .. } => "RawBlock",
            wdconv_ir::Atom::FootnoteReference(_) => "FootnoteReference",
            wdconv_ir::Atom::Citation(_) => "Citation",
        },
    }
}

/// Apply a single Lua handler table (e.g. `{ Str = fn, Para = fn }`) bottom-up over `doc.children`.
pub fn apply_handler_table<'a>(
    lua: &Lua,
    arena: &'a Bump,
    doc: &mut Document<'a>,
    handlers: &Table,
) -> Result<(), LuaFilterError> {
    let mut new_children = BVec::new_in(arena);
    let old_children = std::mem::replace(&mut doc.children, BVec::new_in(arena));
    for child in old_children {
        let mut filtered = filter_node(lua, arena, child, handlers, 0)?;
        new_children.append(&mut filtered);
    }
    doc.children = new_children;
    validate_document(doc, DEFAULT_MAX_DEPTH)
}

fn filter_node<'a>(
    lua: &Lua,
    arena: &'a Bump,
    mut node: Node<'a>,
    handlers: &Table,
    depth: usize,
) -> Result<BVec<'a, Node<'a>>, LuaFilterError> {
    if depth >= DEFAULT_MAX_DEPTH {
        return Err(LuaFilterError::Validation(format!(
            "node depth exceeded {DEFAULT_MAX_DEPTH}"
        )));
    }

    // Bottom-up: filter children first.
    if !node.children.is_empty() {
        let old_kids = std::mem::replace(&mut node.children, BVec::new_in(arena));
        let mut new_kids = BVec::new_in(arena);
        for kid in old_kids {
            let mut filtered = filter_node(lua, arena, kid, handlers, depth + 1)?;
            new_kids.append(&mut filtered);
        }
        node.children = new_kids;
    }

    let tag_name = node_tag_name(&node);
    let func_opt: Option<mlua::Function> = handlers.get(tag_name).ok();
    let Some(func) = func_opt else {
        let mut out = BVec::new_in(arena);
        out.push(node);
        return Ok(out);
    };

    let lua_node = node_to_lua(lua, &node)?;
    let ret: Value = func.call(lua_node)?;

    let mut out = BVec::new_in(arena);
    match ret {
        Value::Nil => {
            out.push(node);
        }
        Value::Table(tbl) => {
            if tbl.contains_key("t")? {
                out.push(lua_to_node(arena, &tbl)?);
            } else {
                // Sequence table: empty => delete, non-empty => splice.
                for item in tbl.sequence_values::<Table>() {
                    out.push(lua_to_node(arena, &item?)?);
                }
            }
        }
        other => {
            return Err(LuaFilterError::Runtime(mlua::Error::RuntimeError(format!(
                "filter `{tag_name}` returned unsupported value `{}` (expected nil, node, or list)",
                other.type_name()
            ))));
        }
    }
    Ok(out)
}

/// Re-validate post-filter tree balance and nesting depth without recursion.
pub fn validate_document(doc: &Document<'_>, max_depth: usize) -> Result<(), LuaFilterError> {
    let mut stack: Vec<(&[Node<'_>], usize)> = vec![(&doc.children, 0)];
    while let Some((slice, idx)) = stack.last_mut() {
        if *idx >= slice.len() {
            stack.pop();
            continue;
        }
        let node = &slice[*idx];
        *idx += 1;
        if stack.len() > max_depth {
            return Err(LuaFilterError::Validation(format!(
                "post-filter nesting depth exceeded {max_depth}"
            )));
        }
        if !node.children.is_empty() {
            stack.push((&node.children, 0));
        }
    }
    Ok(())
}
