//! Conversion planning: output path generation, TOC hierarchy, and path mapping.

use crate::error::Error;
use crate::model::{ChapterId, ChapterKind, SourceFile, SourceNode, TocEntry};
use crate::options::{ConvertOptions, SectionPages};
use crate::report::Report;
use crate::scan::SourceTree;
use crate::util::{generate_slug, prettify_name};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

/// An individual planned document in the EPUB package reading order.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanEntry {
    /// Zero-based spine index and chapter identifier.
    pub id: ChapterId,
    /// Whether this entry is content or a generated section page.
    pub kind: ChapterKind,
    /// Display title for the chapter or section.
    pub title: String,
    /// Original filesystem path (None for generated section pages).
    pub source_path: Option<PathBuf>,
    /// Relative path within the source folder.
    pub rel_source_path: Option<PathBuf>,
    /// Relative path within OEBPS (e.g. `text/0001_intro.xhtml`).
    pub epub_path: String,
}

/// The complete publication plan ready for conversion or dry-run inspection.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Publication title.
    pub title: String,
    /// All planned chapters in sequential reading order.
    pub entries: Vec<PlanEntry>,
    /// Hierarchical Table of Contents tree.
    pub toc: Vec<TocEntry>,
    /// Map from source file paths (canonical and relative) to final EPUB paths.
    pub path_map: HashMap<PathBuf, String>,
    /// Maximum nesting depth in the TOC.
    pub max_depth: usize,
}

impl Plan {
    /// Formats the plan as a visual tree structure for console display.
    #[must_use]
    pub fn tree_string(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Plan for '{}':\n", self.title));
        for (i, entry) in self.toc.iter().enumerate() {
            let is_last = i == self.toc.len() - 1;
            format_toc_tree(entry, "", is_last, &self.entries, &mut out);
        }
        out
    }
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.tree_string())
    }
}

fn format_toc_tree(
    toc_entry: &TocEntry,
    prefix: &str,
    is_last: bool,
    entries: &[PlanEntry],
    out: &mut String,
) {
    let branch = if is_last { "└── " } else { "├── " };
    let child_prefix = if is_last { "    " } else { "│   " };

    let target_epub = entries
        .get(toc_entry.target)
        .map(|e| e.epub_path.as_str())
        .unwrap_or("unknown");

    let is_section = entries
        .get(toc_entry.target)
        .map(|e| matches!(e.kind, ChapterKind::SectionPage { .. }))
        .unwrap_or(false);

    let tag = if is_section { " (section)" } else { "" };

    out.push_str(&format!(
        "{prefix}{branch}{} [{target_epub}]{tag}\n",
        toc_entry.title
    ));

    let next_prefix = format!("{prefix}{child_prefix}");
    for (i, child) in toc_entry.children.iter().enumerate() {
        let child_last = i == toc_entry.children.len() - 1;
        format_toc_tree(child, &next_prefix, child_last, entries, out);
    }
}

/// Constructs a [`Plan`] from a scanned [`SourceTree`].
///
/// # Errors
///
/// Returns [`Error`] if planning fails.
pub fn create_plan(
    tree: &SourceTree,
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<Plan, Error> {
    let mut planner = Planner {
        options,
        entries: Vec::new(),
        path_map: HashMap::new(),
        seq: 1,
        max_depth: 1,
    };

    let toc = planner.plan_nodes(&tree.nodes, 1)?;

    let mut chapter_count = 0;
    let mut section_count = 0;
    for entry in &planner.entries {
        match entry.kind {
            ChapterKind::Content => chapter_count += 1,
            ChapterKind::SectionPage { .. } => section_count += 1,
        }
    }

    report.chapters = chapter_count;
    report.sections = section_count;

    if planner.max_depth > 4
        && !report
            .warnings
            .iter()
            .any(|w| w.kind == crate::report::WarningKind::DeepNesting)
    {
        report.push_warning(crate::report::Warning::new(
            crate::report::WarningKind::DeepNesting,
            format!(
                "directory tree nesting exceeds 4 levels (depth {}); some e-readers may display deep TOC hierarchies poorly",
                planner.max_depth
            ),
        ));
    }

    if !crate::options::validate_bcp47_shape(&options.language)
        && !report
            .warnings
            .iter()
            .any(|w| w.kind == crate::report::WarningKind::InvalidLanguageTag)
    {
        report.push_warning(crate::report::Warning::new(
            crate::report::WarningKind::InvalidLanguageTag,
            format!(
                "language tag '{}' does not conform to standard BCP 47 formatting",
                options.language
            ),
        ));
    }

    Ok(Plan {
        title: options.title.clone(),
        entries: planner.entries,
        toc,
        path_map: planner.path_map,
        max_depth: planner.max_depth,
    })
}

struct Planner<'a> {
    options: &'a ConvertOptions,
    entries: Vec<PlanEntry>,
    path_map: HashMap<PathBuf, String>,
    seq: usize,
    max_depth: usize,
}

impl<'a> Planner<'a> {
    fn plan_nodes(&mut self, nodes: &[SourceNode], depth: usize) -> Result<Vec<TocEntry>, Error> {
        if depth > self.options.max_depth {
            return Err(Error::MaxDepthExceeded {
                max_depth: self.options.max_depth,
                path: PathBuf::from(format!("depth {depth}")),
            });
        }
        self.max_depth = self.max_depth.max(depth);
        let mut toc_entries = Vec::with_capacity(nodes.len());

        for node in nodes {
            match node {
                SourceNode::File(file) => {
                    let entry = self.plan_file(file)?;
                    toc_entries.push(TocEntry::new(entry.title, entry.id));
                }
                SourceNode::Dir {
                    name,
                    rel,
                    children,
                } => {
                    if depth + 1 > self.options.max_depth {
                        return Err(Error::MaxDepthExceeded {
                            max_depth: self.options.max_depth,
                            path: rel.clone(),
                        });
                    }
                    if let Some(toc_entry) = self.plan_dir(name, children, depth)? {
                        toc_entries.push(toc_entry);
                    }
                }
            }
        }

        Ok(toc_entries)
    }

    fn plan_file(&mut self, file: &SourceFile) -> Result<PlanEntry, Error> {
        let id = self.entries.len();
        let stem = file
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();

        let title = prettify_name(&stem);
        let slug = generate_slug(&title, 40);

        let epub_path = if slug.is_empty() {
            format!("text/{:04}.xhtml", self.seq)
        } else {
            format!("text/{:04}_{slug}.xhtml", self.seq)
        };
        self.seq += 1;

        let entry = PlanEntry {
            id,
            kind: ChapterKind::Content,
            title,
            source_path: Some(file.path.clone()),
            rel_source_path: Some(file.rel.clone()),
            epub_path: epub_path.clone(),
        };

        // Register both canonical path and relative path in path_map
        self.path_map.insert(file.path.clone(), epub_path.clone());
        self.path_map.insert(file.rel.clone(), epub_path);
        self.entries.push(entry.clone());

        Ok(entry)
    }

    fn plan_dir(
        &mut self,
        name: &str,
        children: &[SourceNode],
        depth: usize,
    ) -> Result<Option<TocEntry>, Error> {
        let section_title = prettify_name(name);

        match self.options.section_pages {
            SectionPages::All => {
                let id = self.entries.len();
                let slug = generate_slug(&section_title, 40);
                let epub_path = if slug.is_empty() {
                    format!("text/{:04}.xhtml", self.seq)
                } else {
                    format!("text/{:04}_{slug}.xhtml", self.seq)
                };
                self.seq += 1;

                let section_entry = PlanEntry {
                    id,
                    kind: ChapterKind::SectionPage {
                        depth: depth.min(255) as u8,
                    },
                    title: section_title.clone(),
                    source_path: None,
                    rel_source_path: None,
                    epub_path,
                };
                self.entries.push(section_entry);

                let child_toc = self.plan_nodes(children, depth + 1)?;

                let mut toc = TocEntry::new(section_title, id);
                toc.children = child_toc;
                Ok(Some(toc))
            }
            SectionPages::None => {
                // Section pages disabled: section TOC entry points to first descendant chapter
                let child_toc = self.plan_nodes(children, depth + 1)?;

                // Find the first descendant chapter ID in reading order
                if let Some(target_id) = find_first_descendant_target(&child_toc) {
                    let mut toc = TocEntry::new(section_title, target_id);
                    toc.children = child_toc;
                    Ok(Some(toc))
                } else {
                    Ok(None)
                }
            }
        }
    }
}

fn find_first_descendant_target(toc_list: &[TocEntry]) -> Option<ChapterId> {
    toc_list.first().map(|e| e.target)
}
