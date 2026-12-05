//! BioLang literate notebook (`.bln` and `.bl.md`) parser, serializer, and
//! `.bl` script exporter.
//!
//! Matches `bl notebook`'s format: optional `---` front matter, Markdown prose
//! cells, and fenced ```` ```biolang ```` / ```` ```bl ```` / bare ```` ``` ````
//! executable BioLang cells with optional `# @hide`, `# @skip`, `# @echo`, and
//! `# @hide-output` directives.

use std::path::Path;

/// Starter template for `File > New Notebook`.
pub const STARTER: &str = "\
# BioLang Notebook

Explore data step by step. Run individual cells or press **F5** to run all cells
in the shared session.

```biolang
let seq = dna\"ATGCGATCGATCGTAGCTAGCTAGCATCG\"
println(f\"Length: {seq_len(seq)}, GC: {gc_content(seq):.3f}\")
```

## Summary Table

```biolang
let genes = table([
  {gene: \"TP53\", chrom: \"chr17\", length: 19149},
  {gene: \"BRCA1\", chrom: \"chr17\", length: 81189},
  {gene: \"EGFR\", chrom: \"chr7\", length: 188307},
])

genes |> filter(|row| row.length > 50000)
```
";

/// Whether `path` is a BioLang literate notebook (`.bln` or `.bl.md`).
pub fn is_notebook_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".bln") || lower.ends_with(".bl.md")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Markdown,
    Code,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Directives {
    pub hide_code: bool,
    pub skip: bool,
    pub echo: bool,
    pub hide_output: bool,
}

impl Directives {
    /// Short pill labels for directives present on a cell.
    pub fn badges(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.skip {
            out.push("@skip");
        }
        if self.hide_code {
            out.push("@hide");
        }
        if self.hide_output {
            out.push("@hide-output");
        }
        if self.echo {
            out.push("@echo");
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellSource {
    pub kind: CellKind,
    pub source: String,
}

impl CellSource {
    pub fn markdown(source: impl Into<String>) -> Self {
        Self {
            kind: CellKind::Markdown,
            source: source.into(),
        }
    }

    pub fn code(source: impl Into<String>) -> Self {
        Self {
            kind: CellKind::Code,
            source: source.into(),
        }
    }

    /// Parse leading `# @...` directive comments on a code cell.
    pub fn directives(&self) -> Directives {
        if self.kind != CellKind::Code {
            return Directives::default();
        }
        let mut d = Directives::default();
        for line in self.source.lines() {
            match line.trim() {
                "# @hide" | "# @hide-code" => d.hide_code = true,
                "# @skip" => d.skip = true,
                "# @echo" => d.echo = true,
                "# @hide-output" => d.hide_output = true,
                "" => continue,
                _ => break,
            }
        }
        d
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookDoc {
    /// Optional leading `--- ... ---` front matter (without the `---` fences).
    pub front_matter: Option<String>,
    pub cells: Vec<CellSource>,
}

fn is_biolang_fence(line: &str) -> bool {
    let t = line.trim();
    t == "```" || t == "```biolang" || t == "```bl"
}

fn is_fence_close(line: &str) -> bool {
    line.trim() == "```"
}

fn is_other_fence_open(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("```") && !is_biolang_fence(line)
}

/// Extract optional leading `--- ... ---` YAML-style front matter.
fn split_front_matter(text: &str) -> (Option<String>, &str) {
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (None, text);
    };
    if first.trim() != "---" {
        return (None, text);
    }
    let mut body_offset = first.len();
    let mut fm_end = None;
    let mut has_kv = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            if has_kv {
                fm_end = Some((body_offset, body_offset + line.len()));
            }
            break;
        }
        if trimmed.contains(':') {
            has_kv = true;
        }
        body_offset += line.len();
    }
    if let Some((content_end, rest_start)) = fm_end {
        let fm = text[first.len()..content_end].trim_end_matches(['\r', '\n']);
        (Some(fm.to_string()), &text[rest_start..])
    } else {
        (None, text)
    }
}

/// Parse a `.bln` / `.bl.md` file into cells.
pub fn parse(text: &str) -> NotebookDoc {
    let (front_matter, body) = split_front_matter(text);
    let mut cells = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut code_lines: Vec<&str> = Vec::new();
    let mut in_biolang_fence = false;
    let mut in_other_fence = false;

    let flush_prose = |buf: &mut Vec<&str>, out: &mut Vec<CellSource>| {
        let joined = buf.join("\n");
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            out.push(CellSource::markdown(trimmed.to_string()));
        }
        buf.clear();
    };

    for raw_line in body.lines() {
        let line = raw_line.trim_end_matches('\r');
        if in_biolang_fence {
            if is_fence_close(line) {
                let code = code_lines.join("\n");
                cells.push(CellSource::code(code));
                code_lines.clear();
                in_biolang_fence = false;
            } else {
                code_lines.push(line);
            }
        } else if in_other_fence {
            prose_lines.push(line);
            if is_fence_close(line) {
                in_other_fence = false;
            }
        } else if is_biolang_fence(line) {
            flush_prose(&mut prose_lines, &mut cells);
            in_biolang_fence = true;
        } else if is_other_fence_open(line) {
            prose_lines.push(line);
            in_other_fence = true;
        } else {
            prose_lines.push(line);
        }
    }

    if in_biolang_fence {
        cells.push(CellSource::code(code_lines.join("\n")));
    } else {
        flush_prose(&mut prose_lines, &mut cells);
    }

    if cells.is_empty() {
        cells.push(CellSource::code(String::new()));
    }

    NotebookDoc {
        front_matter,
        cells,
    }
}

/// Serialize a [`NotebookDoc`] back into canonical `.bln` text.
pub fn serialize(doc: &NotebookDoc) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(fm) = &doc.front_matter {
        parts.push(format!("---\n{fm}\n---"));
    }
    for cell in &doc.cells {
        match cell.kind {
            CellKind::Markdown => {
                let trimmed = cell.source.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
            CellKind::Code => {
                let code = cell.source.trim_end_matches(['\r', '\n']);
                parts.push(format!("```biolang\n{code}\n```"));
            }
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        let mut out = parts.join("\n\n");
        out.push('\n');
        out
    }
}

/// Export all non-`@skip` code cells (with Markdown sections as comments) into
/// a standalone `.bl` script.
pub fn export_script(doc: &NotebookDoc) -> String {
    let mut sections: Vec<String> = Vec::new();
    for cell in &doc.cells {
        match cell.kind {
            CellKind::Markdown => {
                let commented: Vec<String> = cell
                    .source
                    .lines()
                    .map(|line| {
                        let t = line.trim();
                        if t.is_empty() {
                            "#".to_string()
                        } else if t.starts_with('#') {
                            t.to_string()
                        } else {
                            format!("# {t}")
                        }
                    })
                    .collect();
                let block = commented.join("\n");
                if !block.trim().is_empty() {
                    sections.push(block);
                }
            }
            CellKind::Code => {
                if cell.directives().skip {
                    continue;
                }
                let trimmed = cell.source.trim();
                if !trimmed.is_empty() {
                    sections.push(trimmed.to_string());
                }
            }
        }
    }
    let mut out = sections.join("\n\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_bln_and_bl_md_extensions() {
        assert!(is_notebook_path(Path::new("analysis.bln")));
        assert!(is_notebook_path(Path::new("REPORT.BLN")));
        assert!(is_notebook_path(Path::new("study.bl.md")));
        assert!(!is_notebook_path(Path::new("script.bl")));
        assert!(!is_notebook_path(Path::new("README.md")));
    }

    #[test]
    fn parses_front_matter_prose_code_and_preserves_other_fences() {
        let text = "\
---
title: Demo
authors: Alice
---

# Intro

Shell example stays prose:

```bash
echo hi
```

```biolang
# @hide-output
let x = 1 + 1
```

## Next

```bl
# @skip
println(x)
```
";
        let doc = parse(text);
        assert_eq!(
            doc.front_matter.as_deref(),
            Some("title: Demo\nauthors: Alice")
        );
        assert_eq!(doc.cells.len(), 4);
        assert_eq!(doc.cells[0].kind, CellKind::Markdown);
        assert!(doc.cells[0].source.contains("```bash"));

        assert_eq!(doc.cells[1].kind, CellKind::Code);
        assert!(doc.cells[1].directives().hide_output);
        assert!(!doc.cells[1].directives().skip);

        assert_eq!(doc.cells[2].kind, CellKind::Markdown);
        assert_eq!(doc.cells[2].source, "## Next");

        assert_eq!(doc.cells[3].kind, CellKind::Code);
        assert!(doc.cells[3].directives().skip);

        // Round-trip serialize -> parse preserves structure and directives.
        let round_trip = parse(&serialize(&doc));
        assert_eq!(round_trip, doc);

        // Export script omits `@skip` cell.
        let script = export_script(&doc);
        assert!(script.contains("let x = 1 + 1"));
        assert!(!script.contains("println(x)"));
    }

    #[test]
    fn parses_the_bundled_tutorial_notebook() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/examples/tutorials/notebooks.bln");
        let text = std::fs::read_to_string(&path).expect("tutorial notebook exists");
        let doc = parse(&text);
        let code_cells = doc
            .cells
            .iter()
            .filter(|c| c.kind == CellKind::Code)
            .count();
        let md_cells = doc
            .cells
            .iter()
            .filter(|c| c.kind == CellKind::Markdown)
            .count();
        assert_eq!(code_cells, 5);
        assert!(md_cells >= 5);
    }
}
