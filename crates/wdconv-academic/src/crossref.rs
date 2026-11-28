//! Numbered cross-chapter reference index and per-kind counter engine (M20).

use std::collections::HashMap;

/// Supported cross-reference target categories, inferred from ID prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrossRefKind {
    Figure,
    Table,
    Equation,
    Listing,
}

impl CrossRefKind {
    /// Infer the cross-reference kind from an anchor ID prefix (`fig:`, `tbl:`, `eq:`, `lst:`).
    pub fn from_id(id: &str) -> Option<Self> {
        let trimmed = id.trim();
        if trimmed.starts_with("fig:") {
            Some(Self::Figure)
        } else if trimmed.starts_with("tbl:") {
            Some(Self::Table)
        } else if trimmed.starts_with("eq:") {
            Some(Self::Equation)
        } else if trimmed.starts_with("lst:") {
            Some(Self::Listing)
        } else {
            None
        }
    }

    /// Human-readable singular label for formatted references (e.g. `"Figure"`).
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Figure => "Figure",
            Self::Table => "Table",
            Self::Equation => "Equation",
            Self::Listing => "Listing",
        }
    }
}

/// A single indexed cross-reference target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossRefEntry {
    pub id: String,
    pub kind: CrossRefKind,
    pub number: usize,
    pub chapter_index: usize,
    pub chapter_file: String,
}

impl CrossRefEntry {
    /// Format as `"<Kind> <Number>"` (e.g. `"Figure 1"`, `"Table 2"`).
    pub fn formatted_label(&self) -> String {
        format!("{} {}", self.kind.display_name(), self.number)
    }
}

/// Immutable cross-reference lookup map built during the pre-write index pass.
#[derive(Debug, Clone, Default)]
pub struct CrossRefMap {
    entries: HashMap<String, CrossRefEntry>,
}

impl CrossRefMap {
    /// Look up an indexed cross-reference target by its raw ID (without leading `#`).
    pub fn get(&self, id: &str) -> Option<&CrossRefEntry> {
        self.entries.get(id.trim())
    }

    /// Returns `true` if `id` carries a cross-reference prefix (`fig:`, `tbl:`, `eq:`, `lst:`).
    pub fn is_crossref_id(id: &str) -> bool {
        CrossRefKind::from_id(id).is_some()
    }

    /// Number of indexed targets.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no cross-reference targets were indexed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Builder accumulating cross-reference targets in deterministic chapter/document order.
#[derive(Debug, Default)]
pub struct CrossRefMapBuilder {
    entries: HashMap<String, CrossRefEntry>,
    fig_count: usize,
    tbl_count: usize,
    eq_count: usize,
    lst_count: usize,
}

impl CrossRefMapBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an anchor ID if it has a recognized cross-reference prefix (`fig:`, `tbl:`, `eq:`, `lst:`).
    /// Duplicate IDs keep their original number without incrementing the counter.
    pub fn register(
        &mut self,
        id: &str,
        chapter_index: usize,
        chapter_file: impl Into<String>,
    ) -> Option<&CrossRefEntry> {
        let kind = CrossRefKind::from_id(id)?;
        Some(self.register_with_kind(id, kind, chapter_index, chapter_file))
    }

    /// Register an anchor ID with an explicit [`CrossRefKind`].
    pub fn register_with_kind(
        &mut self,
        id: &str,
        kind: CrossRefKind,
        chapter_index: usize,
        chapter_file: impl Into<String>,
    ) -> &CrossRefEntry {
        let key = id.trim().to_string();
        if !self.entries.contains_key(&key) {
            let counter = match kind {
                CrossRefKind::Figure => &mut self.fig_count,
                CrossRefKind::Table => &mut self.tbl_count,
                CrossRefKind::Equation => &mut self.eq_count,
                CrossRefKind::Listing => &mut self.lst_count,
            };
            *counter += 1;
            let entry = CrossRefEntry {
                id: key.clone(),
                kind,
                number: *counter,
                chapter_index,
                chapter_file: chapter_file.into(),
            };
            self.entries.insert(key.clone(), entry);
        }
        &self.entries[&key]
    }

    /// Finalize into an immutable [`CrossRefMap`].
    pub fn build(self) -> CrossRefMap {
        CrossRefMap {
            entries: self.entries,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_increment_per_kind_across_chapters() {
        let mut b = CrossRefMapBuilder::new();
        assert_eq!(
            b.register("fig:arch", 0, "text/ch0001.xhtml")
                .unwrap()
                .formatted_label(),
            "Figure 1"
        );
        assert_eq!(
            b.register("tbl:metrics", 0, "text/ch0001.xhtml")
                .unwrap()
                .formatted_label(),
            "Table 1"
        );
        assert_eq!(
            b.register("fig:flow", 1, "text/ch0002.xhtml")
                .unwrap()
                .formatted_label(),
            "Figure 2"
        );
        assert_eq!(
            b.register("eq:euler", 1, "text/ch0002.xhtml")
                .unwrap()
                .formatted_label(),
            "Equation 1"
        );
        assert_eq!(
            b.register("lst:main", 2, "text/ch0003.xhtml")
                .unwrap()
                .formatted_label(),
            "Listing 1"
        );
        // Duplicate ID does not increment counter
        assert_eq!(
            b.register("fig:arch", 2, "text/ch0003.xhtml")
                .unwrap()
                .number,
            1
        );
        // Non-prefix ID is ignored
        assert!(b.register("sec:intro", 0, "text/ch0001.xhtml").is_none());

        let map = b.build();
        assert_eq!(map.len(), 5);
        assert_eq!(
            map.get("fig:flow").unwrap().chapter_file,
            "text/ch0002.xhtml"
        );
    }
}
