//! Starter BioLang project templates (`File > New Bio Project…`).
//!
//! Each template scaffolds a self-contained folder with runnable `.bl` scripts,
//! optional `.bln` notebook, and tiny sample bioinformatics datasets so users
//! can press `F5` immediately.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub struct ProjectFile {
    pub rel_path: &'static str,
    pub content: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct ProjectTemplate {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub entry_file: &'static str,
    pub files: &'static [ProjectFile],
}

pub const TEMPLATES: &[ProjectTemplate] = &[
    ProjectTemplate {
        id: "rnaseq",
        name: "RNA-seq Differential Expression",
        summary: "Starter DE table, significant gene filtering, and Volcano-ready summary + notebook.",
        entry_file: "analysis.bl",
        files: &[
            ProjectFile {
                rel_path: "analysis.bl",
                content: r#"# RNA-seq Differential Expression Starter
# Press F5 to run the full script or Ctrl+Enter to step line-by-line.

let de = read_csv("data/de_results.csv")
println(f"Loaded {nrow(de)} genes")

let sig = de
    |> filter(|r| r.padj < 0.05 && abs(r.log2fc) >= 1.0)
    |> sort_by("padj")

println(f"Significant DE genes (padj < 0.05, |log2FC| >= 1): {nrow(sig)}")
sig
"#,
            },
            ProjectFile {
                rel_path: "report.bln",
                content: r#"# RNA-seq DE Report

Interactive BioLang notebook summarizing differentially expressed genes.

```biolang
let de = read_csv("data/de_results.csv")
de |> filter(|r| r.padj < 0.05) |> sort_by("padj")
```
"#,
            },
            ProjectFile {
                rel_path: "data/de_results.csv",
                content: "gene,chrom,baseMean,log2fc,padj\nTP53,chr17,1840.2,-2.15,0.00012\nBRCA1,chr17,920.5,-1.64,0.0018\nMYC,chr8,4120.0,2.85,0.00003\nEGFR,chr7,2310.4,1.92,0.0042\nGAPDH,chr12,15200.1,0.08,0.89\nACTB,chr7,19400.8,-0.04,0.94\nCDK2,chr12,1105.3,1.45,0.019\nPTEN,chr10,780.9,-1.32,0.031\n",
            },
            ProjectFile {
                rel_path: "README.md",
                content: "# RNA-seq Differential Expression Project\n\nOpen `analysis.bl` or `report.bln` in BioLang Studio and press `F5`.\n",
            },
        ],
    },
    ProjectTemplate {
        id: "variants",
        name: "Variant Filtering & QC",
        summary: "Load a sample VCF, filter PASS high-quality calls, and inspect in Table or Genome Browser.",
        entry_file: "variants.bl",
        files: &[
            ProjectFile {
                rel_path: "variants.bl",
                content: r#"# Variant Filtering & QC Starter
# Tip: open data/sample.vcf and click "Genome Track" to view calls on chr17.

let calls = read_vcf("data/sample.vcf")
println(f"Total calls: {len(calls)}")

let passed = calls |> filter(|v| v.filter == "PASS" && v.qual >= 50.0)
println(f"High-confidence PASS calls (QUAL >= 50): {len(passed)}")
passed
"#,
            },
            ProjectFile {
                rel_path: "data/sample.vcf",
                content: "##fileformat=VCFv4.2\n##contig=<ID=chr17,length=83257441>\n#CHROM\tPOS\tID\tREF\tALT\tQUAL\tFILTER\tINFO\nchr17\t7673802\trs28934576\tG\tA\t99.0\tPASS\tDP=84;AF=0.48\nchr17\t7674220\trs121913343\tC\tT\t87.5\tPASS\tDP=72;AF=0.51\nchr17\t7675088\t.\tA\tG\t18.2\tLowQual\tDP=9;AF=0.11\nchr17\t7676154\trs1042522\tG\tC\t112.0\tPASS\tDP=96;AF=0.99\n",
            },
        ],
    },
    ProjectTemplate {
        id: "seq_qc",
        name: "Sequence QC & Motif Scan",
        summary: "Inspect FASTA sequences, GC content, reverse complements, and ORF lengths.",
        entry_file: "seq_qc.bl",
        files: &[
            ProjectFile {
                rel_path: "seq_qc.bl",
                content: r#"# Sequence QC & Motif Scan Starter

let records = read_fasta("data/targets.fasta")
let summary = records |> map(|r| {
    id: r.id,
    length: len(r.seq),
    gc: round(gc_content(r.seq) * 100.0, 2)
}) |> to_table()

println(f"Analyzed {nrow(summary)} target sequences")
summary
"#,
            },
            ProjectFile {
                rel_path: "data/targets.fasta",
                content: ">TP53_exon5\nATGGAGGAGCCGCAGTCAGATCCTAGCGTCGAGCCCCCTCTGAGTCAGGAAACATTTTCAGACCTATGGAAACTACTTCCTGAAAACAACGTTCTG\n>BRCA1_ring\nATGGATTTATCTGCTCTTCGCGTTGAAGAAGTACAAAATGTCATTAATGCTATGCAGAAAATCTTAGAGTGTCCCATCTGTCTGGAGTTGATCAAG\n>EGFR_kinase\nATGCGACCCTCCGGGACGGCCGGGGCAGCGCTCCTGGCGCTGCTGGCTGCGCTCTGCCCGGCGAGTCGGGCTCTGGAGGAAAAGAAAGTTTGCCAA\n",
            },
        ],
    },
    ProjectTemplate {
        id: "pipeline",
        name: "Minimal BioLang Pipeline",
        summary: "Clean starter script with reusable helper functions and Pipe X-Ray stages.",
        entry_file: "pipeline.bl",
        files: &[
            ProjectFile {
                rel_path: "pipeline.bl",
                content: r#"# Minimal BioLang Pipeline

# Normalize a gene score relative to sequence length
fn score_per_kb(score, bp) {
    score / (bp / 1000.0)
}

let genes = table([
    {gene: "TP53", chrom: "chr17", length: 19149, score: 94.2},
    {gene: "BRCA1", chrom: "chr17", length: 81189, score: 88.5},
    {gene: "EGFR", chrom: "chr7", length: 188307, score: 76.0},
    {gene: "MYC", chrom: "chr8", length: 6001, score: 91.8},
])

genes
    |> filter(|r| r.score >= 80.0)
    |> sort_by("score", desc: true)
"#,
            },
            ProjectFile {
                rel_path: "README.md",
                content: "# BioLang Pipeline\n\nRun `pipeline.bl` in BioLang Studio (`F5`) with Pipe X-Ray enabled.\n",
            },
        ],
    },
];

/// Materialize `template` into `target_dir`, creating parent directories as
/// needed, and return the path to the main entry file to open.
pub fn scaffold(template: &ProjectTemplate, target_dir: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(target_dir)?;
    for file in template.files {
        let dest = target_dir.join(file.rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, file.content)?;
    }
    Ok(target_dir.join(template.entry_file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_script_parses_cleanly() {
        for tpl in TEMPLATES {
            for file in tpl.files {
                if file.rel_path.ends_with(".bl") {
                    let tokens = bl_lexer::Lexer::new(file.content)
                        .tokenize()
                        .expect(file.rel_path);
                    let parsed = bl_parser::Parser::new(tokens)
                        .parse()
                        .expect(file.rel_path);
                    assert!(
                        !parsed.has_errors(),
                        "parse errors in {}/{}: {:?}",
                        tpl.id,
                        file.rel_path,
                        parsed.errors
                    );
                }
            }
        }
    }

    #[test]
    fn scaffolds_project_files_to_disk() {
        let dir = std::env::temp_dir().join(format!("biolang-tpl-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let entry = scaffold(&TEMPLATES[0], &dir).expect("scaffold");
        assert!(entry.is_file());
        assert!(dir.join("data/de_results.csv").is_file());
        assert!(dir.join("report.bln").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
