//! Fast recursive Find-in-Files search across editable files in a workspace.

use std::path::{Path, PathBuf};

use crate::files;

/// Maximum matches returned per search so broad queries stay instant.
pub const MAX_MATCHES: usize = 300;
/// Maximum files inspected per search.
const MAX_FILES: usize = 4_000;
/// Maximum preview characters per matching line.
const MAX_PREVIEW_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub path: PathBuf,
    /// Relative path inside the workspace (forward slashes).
    pub rel_path: String,
    /// 1-based line number.
    pub line: usize,
    /// 0-based UTF-16 column offset of the first match on the line.
    pub column: usize,
    /// Trimmed single-line preview of the matching line.
    pub preview: String,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub matches: Vec<SearchMatch>,
    pub files_searched: usize,
    pub truncated: bool,
}

/// Search `root` recursively for `query`. Blank queries return empty results.
pub fn find_in_files(root: &Path, query: &str, case_sensitive: bool) -> SearchResults {
    let needle = query.trim();
    if needle.is_empty() {
        return SearchResults::default();
    }
    let needle_cmp = if case_sensitive {
        needle.to_string()
    } else {
        needle.to_lowercase()
    };

    let mut results = SearchResults::default();
    walk(root, root, &needle_cmp, case_sensitive, &mut results);
    results
}

fn walk(
    root: &Path,
    dir: &Path,
    needle: &str,
    case_sensitive: bool,
    results: &mut SearchResults,
) {
    if results.truncated || results.files_searched >= MAX_FILES {
        results.truncated = true;
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(bool, String, PathBuf)> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_skipped(&name) {
                return None;
            }
            let is_dir = entry.file_type().ok()?.is_dir();
            Some((is_dir, name, entry.path()))
        })
        .collect();
    entries.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });

    for (is_dir, _, path) in entries {
        if results.truncated {
            return;
        }
        if is_dir {
            walk(root, &path, needle, case_sensitive, results);
            continue;
        }
        if !files::is_editable(&path) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > files::MAX_EDITOR_BYTES {
            continue;
        }
        results.files_searched += 1;
        if results.files_searched > MAX_FILES {
            results.truncated = true;
            return;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let rel_path = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        for (line_idx, raw_line) in content.lines().enumerate() {
            let line = raw_line.trim_end_matches('\r');
            let found_byte = if case_sensitive {
                line.find(needle)
            } else {
                line.to_lowercase().find(needle)
            };
            if let Some(byte_col) = found_byte {
                let col_utf16 = line
                    .get(..byte_col.min(line.len()))
                    .map(|prefix| prefix.encode_utf16().count())
                    .unwrap_or(0);
                results.matches.push(SearchMatch {
                    path: path.clone(),
                    rel_path: rel_path.clone(),
                    line: line_idx + 1,
                    column: col_utf16,
                    preview: trim_preview(line),
                });
                if results.matches.len() >= MAX_MATCHES {
                    results.truncated = true;
                    return;
                }
            }
        }
    }
}

fn is_skipped(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules" | "__pycache__")
}

fn trim_preview(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() > MAX_PREVIEW_CHARS {
        let cut: String = trimmed.chars().take(MAX_PREVIEW_CHARS - 1).collect();
        format!("{cut}…")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_editable_files_and_skips_hidden_and_binary_files() {
        let root = std::env::temp_dir().join(format!("biolang-studio-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();

        std::fs::write(root.join("src/pipeline.bl"), "let seq = dna\"ACGT\"\nlet gc = gc_content(seq)\n").unwrap();
        std::fs::write(root.join("README.md"), "Compute GC_CONTENT fast\n").unwrap();
        std::fs::write(root.join(".git/ignored.txt"), "gc_content should not match\n").unwrap();
        std::fs::write(root.join("reads.bam"), "gc_content binary\n").unwrap();

        let insensitive = find_in_files(&root, "gc_content", false);
        assert_eq!(insensitive.matches.len(), 2);
        assert!(insensitive.matches.iter().any(|m| m.rel_path == "src/pipeline.bl" && m.line == 2));
        assert!(insensitive.matches.iter().any(|m| m.rel_path == "README.md" && m.line == 1));

        let sensitive = find_in_files(&root, "gc_content", true);
        assert_eq!(sensitive.matches.len(), 1);
        assert_eq!(sensitive.matches[0].rel_path, "src/pipeline.bl");

        let _ = std::fs::remove_dir_all(&root);
    }
}
