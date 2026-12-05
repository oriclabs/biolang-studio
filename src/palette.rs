//! Command Palette & Quick Open ranking for BioLang Studio (`Ctrl+Shift+P`).

use std::path::PathBuf;

/// Maximum palette entries displayed at once.
pub const MAX_PALETTE_RESULTS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteTarget {
    Command(&'static str),
    Tab(usize),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    pub category: &'static str,
    pub label: String,
    pub shortcut: &'static str,
    pub target: PaletteTarget,
}

/// Filter and rank `items` against `query`: prefix matches on `label` first,
/// then substring matches on `label`, then matches on `category`, then
/// multi-word token matches (all space-separated terms present).
pub fn filter(items: &[PaletteItem], query: &str) -> Vec<PaletteItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.iter().take(MAX_PALETTE_RESULTS).cloned().collect();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut ranked: Vec<(u8, &PaletteItem)> = items
        .iter()
        .filter_map(|item| {
            let label = item.label.to_lowercase();
            let category = item.category.to_lowercase();
            let rank = if label.starts_with(&q) {
                0
            } else if label.contains(&q) {
                1
            } else if category.contains(&q) {
                2
            } else if words.len() > 1
                && words
                    .iter()
                    .all(|w| label.contains(w) || category.contains(w))
            {
                3
            } else {
                return None;
            };
            Some((rank, item))
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .take(MAX_PALETTE_RESULTS)
        .map(|(_, item)| item.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(category: &'static str, label: &str, cmd: &'static str) -> PaletteItem {
        PaletteItem {
            category,
            label: label.to_string(),
            shortcut: "",
            target: PaletteTarget::Command(cmd),
        }
    }

    #[test]
    fn ranks_prefix_before_substring_and_supports_multi_word_queries() {
        let items = vec![
            item("Run", "Stop Run", "stop"),
            item("Run", "Run Script", "run"),
            item("Run", "Restart Session", "restart"),
            item("View", "Genome Browser", "genome"),
        ];

        let run_hits = filter(&items, "run");
        assert_eq!(run_hits[0].label, "Run Script");
        assert_eq!(run_hits[1].label, "Stop Run");

        let multi = filter(&items, "view genome");
        assert_eq!(multi.len(), 1);
        assert_eq!(multi[0].label, "Genome Browser");

        assert!(filter(&items, "nonexistent").is_empty());
    }
}
