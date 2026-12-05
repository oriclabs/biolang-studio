//! What ships inside the studio: example scripts and the builtin reference.
//!
//! Both are embedded at compile time so the binary has no data directory to
//! lose. The Rosalind packs in `packs/` are deliberately not here: they are
//! marked `publish_source = false` because Rosalind asks that solutions not be
//! redistributed, and a binary is a redistribution.

use std::sync::LazyLock;

use include_dir::{include_dir, Dir};
use serde::Deserialize;

static EXAMPLES: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/assets/examples");

/// Generated from the BioLang CLI's builtin table (synced via
/// `scripts/sync-assets.ps1`), so Studio and the CLI describe the same language.
const BUILTIN_METADATA: &str = include_str!("../assets/builtin-metadata.json");

/// Help results shown at once. The list is not virtualised, and nobody reads
/// past the first screen of a search.
const MAX_HELP_RESULTS: usize = 200;

pub struct Example {
    /// The folder under `examples/`, or "Start here" for the top level.
    pub group: String,
    pub name: String,
    pub source: &'static str,
}

/// Every embedded `.bl` example, top-level files first, then by folder.
pub fn examples() -> &'static [Example] {
    static LIST: LazyLock<Vec<Example>> = LazyLock::new(|| {
        let mut list = Vec::new();
        collect(&EXAMPLES, &mut list);
        list.sort_by(|left, right| {
            let top = |example: &Example| example.group != "Start here";
            top(left)
                .cmp(&top(right))
                .then_with(|| left.group.cmp(&right.group))
                .then_with(|| left.name.cmp(&right.name))
        });
        list
    });
    &LIST
}

fn collect(directory: &'static Dir<'static>, out: &mut Vec<Example>) {
    for file in directory.files() {
        let path = file.path();
        let is_example = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|ext| ext == "bl" || ext == "bln");
        if !is_example {
            continue;
        }
        let Some(source) = file.contents_utf8() else {
            continue;
        };
        let group = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| "Start here".to_string());
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        out.push(Example {
            group,
            name,
            source,
        });
    }
    for child in directory.dirs() {
        collect(child, out);
    }
}

#[derive(Deserialize)]
pub struct Builtin {
    pub name: String,
    pub signature: String,
    pub category: String,
    pub summary: String,
    pub example: Option<String>,
}

#[derive(Deserialize)]
struct Metadata {
    builtins: Vec<Builtin>,
}

pub fn builtins() -> &'static [Builtin] {
    static LIST: LazyLock<Vec<Builtin>> = LazyLock::new(|| {
        // The file is checked in and generated, so failing to parse it is a
        // build mistake. An empty reference is a better failure than a
        // studio that will not start.
        let mut list = serde_json::from_str::<Metadata>(BUILTIN_METADATA)
            .map(|metadata| metadata.builtins)
            .unwrap_or_default();
        list.sort_by(|left, right| left.name.cmp(&right.name));
        list
    });
    &LIST
}

/// Builtins matching `query`: names starting with it first, then names
/// containing it, then matches in the category or summary. An empty query
/// lists everything, up to the limit.
pub fn search_builtins(query: &str) -> Vec<&'static Builtin> {
    let query = query.trim().to_lowercase();
    let all = builtins();
    if query.is_empty() {
        return all.iter().take(MAX_HELP_RESULTS).collect();
    }
    let mut ranked: Vec<(u8, &Builtin)> = all
        .iter()
        .filter_map(|builtin| {
            let name = builtin.name.to_lowercase();
            let rank = if name.starts_with(&query) {
                0
            } else if name.contains(&query) {
                1
            } else if builtin.category.to_lowercase().contains(&query)
                || builtin.summary.to_lowercase().contains(&query)
            {
                2
            } else {
                return None;
            };
            Some((rank, builtin))
        })
        .collect();
    // Stable, so names stay alphabetical within a rank.
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .take(MAX_HELP_RESULTS)
        .map(|(_, builtin)| builtin)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_are_embedded_with_the_top_level_first() {
        let examples = examples();
        assert!(examples.len() > 50, "only {} examples", examples.len());
        assert_eq!(examples[0].group, "Start here");
        assert!(examples
            .iter()
            .any(|example| example.group == "tutorials" && example.name == "hello-genomics.bl"));
        assert!(examples.iter().all(|example| !example.source.is_empty()));
    }

    #[test]
    fn every_embedded_example_parses() {
        // An example that no longer parses would open in the editor as an
        // error; the repository's own check covers running them.
        for example in examples() {
            if example.name.ends_with(".bln") {
                let doc = crate::notebook::parse(example.source);
                for (index, cell) in doc
                    .cells
                    .iter()
                    .filter(|c| c.kind == crate::notebook::CellKind::Code)
                    .enumerate()
                {
                    assert_eq!(
                        crate::session::syntax_error(&cell.source),
                        None,
                        "{}/{} cell {} does not parse",
                        example.group,
                        example.name,
                        index + 1
                    );
                }
            } else {
                assert_eq!(
                    crate::session::syntax_error(example.source),
                    None,
                    "{}/{} does not parse",
                    example.group,
                    example.name
                );
            }
        }
    }

    #[test]
    fn the_builtin_reference_loads() {
        assert!(builtins().len() > 1000, "only {} builtins", builtins().len());
        assert!(builtins().iter().any(|builtin| builtin.name == "gc_content"));
    }

    #[test]
    fn search_ranks_prefix_matches_before_substring_matches() {
        let names: Vec<&str> = search_builtins("read_")
            .iter()
            .map(|builtin| builtin.name.as_str())
            .collect();
        assert!(!names.is_empty());
        let first_other = names
            .iter()
            .position(|name| !name.starts_with("read_"))
            .unwrap_or(names.len());
        assert!(first_other > 0);
        assert!(names[first_other..].iter().all(|name| !name.starts_with("read_")));

        assert!(search_builtins("no such builtin anywhere").is_empty());
        assert_eq!(search_builtins("  ").len(), MAX_HELP_RESULTS);
    }
}
