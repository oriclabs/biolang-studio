//! The workspace file listing shown in the sidebar.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Entries listed at most. A sidebar is not a file manager, and a folder with
/// tens of thousands of files should not stall the window.
const MAX_ENTRIES: usize = 2_000;

/// Files larger than this are not opened in the editor.
pub const MAX_EDITOR_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
}

/// List `root`, descending only into directories in `expanded`. Directories
/// sort before files; both sort by name without regard to case.
pub fn list(root: &Path, expanded: &HashSet<PathBuf>) -> Vec<Entry> {
    let mut entries = Vec::new();
    walk(root, 0, expanded, &mut entries);
    entries
}

fn walk(directory: &Path, depth: usize, expanded: &HashSet<PathBuf>, out: &mut Vec<Entry>) {
    let Ok(read) = std::fs::read_dir(directory) else {
        return;
    };
    let mut children: Vec<(bool, String, PathBuf)> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_hidden(&name) {
                return None;
            }
            let is_dir = entry.file_type().ok()?.is_dir();
            Some((is_dir, name, entry.path()))
        })
        .collect();
    children.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.to_lowercase().cmp(&right.1.to_lowercase()))
    });

    for (is_dir, name, path) in children {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        let descend = is_dir && expanded.contains(&path);
        out.push(Entry {
            path: path.clone(),
            name,
            depth,
            is_dir,
        });
        if descend {
            walk(&path, depth + 1, expanded, out);
        }
    }
}

/// Dot-directories and build output: never what someone opens a workspace for.
fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules" | "__pycache__")
}

/// Whether a file is text the editor should open, judged by extension. The
/// workspace is full of BAMs, zarr stores, and images that would open as
/// megabytes of mojibake.
pub fn is_editable(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        // README, LICENSE, Dockerfile and similar.
        return true;
    };
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "bl" | "bln"
            | "md"
            | "txt"
            | "csv"
            | "tsv"
            | "json"
            | "jsonl"
            | "toml"
            | "yaml"
            | "yml"
            | "bed"
            | "gff"
            | "gtf"
            | "vcf"
            | "sam"
            | "fa"
            | "fasta"
            | "fq"
            | "fastq"
            | "svg"
            | "html"
            | "log"
            | "sh"
            | "py"
            | "r"
            | "rs"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_directories_first_and_descends_only_when_expanded() {
        let root = std::env::temp_dir().join(format!("biolang-studio-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("b.bl"), "").unwrap();
        std::fs::write(root.join("A.bl"), "").unwrap();
        std::fs::write(root.join("data").join("x.csv"), "").unwrap();

        let collapsed = list(&root, &HashSet::new());
        let names: Vec<&str> = collapsed.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["data", "A.bl", "b.bl"]);

        let expanded = list(&root, &HashSet::from([root.join("data")]));
        let names: Vec<(&str, usize)> = expanded
            .iter()
            .map(|entry| (entry.name.as_str(), entry.depth))
            .collect();
        assert_eq!(names, [("data", 0), ("x.csv", 1), ("A.bl", 0), ("b.bl", 0)]);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn opens_text_formats_and_refuses_binaries() {
        assert!(is_editable(Path::new("pipeline.bl")));
        assert!(is_editable(Path::new("README")));
        assert!(is_editable(Path::new("cohort.VCF")));
        assert!(!is_editable(Path::new("reads.bam")));
        assert!(!is_editable(Path::new("plot.png")));
    }
}
