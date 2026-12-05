//! Editor intelligence for BioLang scripts and notebook cells:
//! - Hover documentation (builtins, live session variables & columns, local definitions)
//! - Go-to-Definition (`fn`, `let`, `const`, `pipeline`, `struct`, `enum`)
//! - Dot completions for live `Table` columns and `Record` keys (including pipe lambdas)

use std::collections::HashSet;
use std::ops::Range;

use crate::complete::{prefix_start, Candidate, Kind};
use crate::session::Variable;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDef {
    pub name: String,
    pub kind: &'static str,
    pub signature: String,
    pub doc: Option<String>,
    pub name_range: Range<usize>,
    pub full_range: Range<usize>,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Return the identifier covering byte `offset` and its byte range, ignoring
/// comments, strings, and numeric literals.
pub fn word_at(source: &str, offset: usize) -> Option<(&str, Range<usize>)> {
    if source.is_empty() {
        return None;
    }
    let mut probe = offset.min(source.len());
    // When the cursor sits right after a word, step back one char if helpful.
    let char_here = source[probe..].chars().next();
    if !char_here.is_some_and(is_ident) && probe > 0 {
        let prev = source[..probe].chars().next_back()?;
        if is_ident(prev) {
            probe -= prev.len_utf8();
        } else {
            return None;
        }
    }
    let spans = crate::highlight::scan(source);
    let in_text = spans.iter().any(|span| {
        (span.style == "comment" || span.style.starts_with("string"))
            && span.range.start <= probe
            && probe < span.range.end
    });
    if in_text {
        return None;
    }
    let start = prefix_start(source, probe);
    let end = probe
        + source[probe..]
            .find(|c: char| !is_ident(c))
            .unwrap_or(source.len() - probe);
    if start >= end {
        return None;
    }
    let word = &source[start..end];
    if word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((word, start..end))
}

/// Scan `source` for BioLang declarations (`fn`, `let`, `const`, `pipeline`,
/// `struct`, `enum`) along with any contiguous `#` comment lines above them.
pub fn scan_definitions(source: &str) -> Vec<SymbolDef> {
    let mut defs = Vec::new();
    let mut doc_lines: Vec<&str> = Vec::new();
    let mut line_start = 0usize;

    for raw in source.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let trimmed_start = line_start + indent;

        if let Some(comment) = trimmed.strip_prefix('#') {
            doc_lines.push(comment.trim());
            line_start += raw.len();
            continue;
        }

        if let Some((kind, kw_len)) = declaration_prefix(trimmed) {
            let after_kw = &trimmed[kw_len..];
            let ws_after = after_kw.len() - after_kw.trim_start().len();
            let rest = &after_kw[ws_after..];
            // Support `let mut x = ...`
            let (extra_skip, name_src) = if kind == "let" {
                if let Some(after_mut) = rest.strip_prefix("mut ") {
                    let s = after_mut.len() - after_mut.trim_start().len();
                    (4 + s, &after_mut[s..])
                } else {
                    (0, rest)
                }
            } else {
                (0, rest)
            };
            let name_len = name_src
                .find(|c: char| !is_ident(c))
                .unwrap_or(name_src.len());
            if name_len > 0 {
                let name = &name_src[..name_len];
                if !name.starts_with(|c: char| c.is_ascii_digit()) {
                    let name_start = trimmed_start + kw_len + ws_after + extra_skip;
                    let name_end = name_start + name_len;
                    let sig = trimmed
                        .split('{')
                        .next()
                        .unwrap_or(trimmed)
                        .trim()
                        .to_string();
                    let doc = if doc_lines.is_empty() {
                        None
                    } else {
                        Some(doc_lines.join("\n"))
                    };
                    defs.push(SymbolDef {
                        name: name.to_string(),
                        kind,
                        signature: sig,
                        doc,
                        name_range: name_start..name_end,
                        full_range: trimmed_start..(line_start + line.len()),
                    });
                }
            }
            doc_lines.clear();
        } else if !trimmed.is_empty() {
            doc_lines.clear();
        }

        line_start += raw.len();
    }

    defs
}

fn declaration_prefix(trimmed: &str) -> Option<(&'static str, usize)> {
    for (kw, kind) in [
        ("fn ", "fn"),
        ("let ", "let"),
        ("const ", "const"),
        ("pipeline ", "pipeline"),
        ("struct ", "struct"),
        ("enum ", "enum"),
    ] {
        if trimmed.starts_with(kw) {
            return Some((kind, kw.len()));
        }
    }
    None
}

/// Build Markdown hover documentation for the symbol under byte `offset`.
pub fn hover_markdown(
    source: &str,
    offset: usize,
    variables: &[Variable],
) -> Option<(String, Range<usize>)> {
    let (word, range) = word_at(source, offset)?;

    // 1. Live session variable (most immediate runtime context).
    if let Some(var) = variables.iter().find(|v| v.name == word) {
        let mut md = format!("```biolang\n{}: {}  # {}\n```", var.name, var.kind, var.summary);
        if !var.fields.is_empty() {
            let shown: Vec<&str> = var.fields.iter().take(12).map(String::as_str).collect();
            let suffix = if var.fields.len() > 12 {
                format!(", … (+{})", var.fields.len() - 12)
            } else {
                String::new()
            };
            let label = if var.kind == "Table" {
                "Columns"
            } else {
                "Fields"
            };
            md.push_str(&format!("\n\n**{label}:** `{}`{suffix}", shown.join("`, `")));
        }
        return Some((md, range));
    }

    // 2. Local definition in the current script.
    let defs = scan_definitions(source);
    if let Some(def) = defs
        .iter()
        .rev()
        .find(|d| d.name == word && d.name_range.start <= range.start)
        .or_else(|| defs.iter().find(|d| d.name == word))
    {
        let mut md = format!("```biolang\n{}\n```", def.signature);
        if let Some(doc) = &def.doc {
            md.push_str(&format!("\n\n{doc}"));
        }
        return Some((md, range));
    }

    // 3. Builtin reference (with real parameter names and summary).
    if let Ok(ix) = crate::library::builtins()
        .binary_search_by(|builtin| builtin.name.as_str().cmp(word))
    {
        let b = &crate::library::builtins()[ix];
        let mut md = format!("```biolang\n{}\n```\n*Builtin · {}*", b.signature, b.category);
        if !b.summary.is_empty() {
            md.push_str(&format!("\n\n{}", b.summary));
        }
        return Some((md, range));
    }

    // 4. Fallback to bl-language builtin signature.
    if let Some(sig) = bl_language::builtin_signature(word) {
        return Some((format!("```biolang\n{sig}\n```\n*BioLang builtin*"), range));
    }

    None
}

/// Locate the definition of the symbol under `offset` within the current file.
/// Returns `(origin_range, target_full_range, target_name_range)`.
pub fn find_definition(
    source: &str,
    offset: usize,
) -> Option<(Range<usize>, Range<usize>, Range<usize>)> {
    let (word, origin) = word_at(source, offset)?;
    let defs = scan_definitions(source);
    // Prefer the closest preceding definition, otherwise the first definition in the file.
    let def = defs
        .iter()
        .rev()
        .find(|d| d.name == word && d.name_range.start <= origin.start)
        .or_else(|| defs.iter().find(|d| d.name == word))?;
    Some((origin, def.full_range.clone(), def.name_range.clone()))
}

/// Suggest table columns or record keys when typing after `<receiver>.<prefix>`.
pub fn dot_candidates(source: &str, offset: usize, variables: &[Variable]) -> Vec<Candidate> {
    let offset = offset.min(source.len());
    let start = prefix_start(source, offset);
    if !source[..start].ends_with('.') {
        return Vec::new();
    }
    let dot_pos = start - 1;
    let recv_start = prefix_start(source, dot_pos);
    let receiver = &source[recv_start..dot_pos];
    if receiver.is_empty() {
        return Vec::new();
    }
    let prefix = &source[start..offset].to_lowercase();

    // 1. Direct match on a live session variable (`genes.` or `record.`).
    if let Some(var) = variables.iter().find(|v| v.name == receiver) {
        return fields_to_candidates(&var.fields, &var.name, prefix);
    }

    // 2. Pipe lambda parameter (`genes |> filter(|row| row.`): look back on the
    //    expression for `|<receiver>|` and find the table variable feeding the pipe.
    if let Some(piped_var) = resolve_piped_receiver(source, recv_start, receiver) {
        if let Some(var) = variables.iter().find(|v| v.name == piped_var) {
            return fields_to_candidates(&var.fields, &var.name, prefix);
        }
    }

    // 3. Generic lambda parameter (`|row| row.` when the pipe source is complex):
    //    if `receiver` appears as a `|receiver|` parameter earlier in the same
    //    statement, suggest fields from live session tables.
    if is_lambda_param(source, recv_start, receiver) {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for var in variables.iter().filter(|v| v.kind == "Table") {
            for field in &var.fields {
                if field.to_lowercase().starts_with(prefix) && seen.insert(field.clone()) {
                    out.push(Candidate {
                        label: field.clone(),
                        kind: Kind::Field,
                        detail: format!("column of {}", var.name),
                        documentation: None,
                    });
                }
            }
        }
        return out;
    }

    Vec::new()
}

fn fields_to_candidates(fields: &[String], owner: &str, prefix: &str) -> Vec<Candidate> {
    fields
        .iter()
        .filter(|field| field.to_lowercase().starts_with(prefix))
        .map(|field| Candidate {
            label: field.clone(),
            kind: Kind::Field,
            detail: format!("field of {owner}"),
            documentation: None,
        })
        .collect()
}

fn is_lambda_param(source: &str, before: usize, param: &str) -> bool {
    let window_start = before.saturating_sub(240);
    let snippet = &source[window_start..before];
    let pat = format!("|{param}|");
    if snippet.contains(&pat) {
        return true;
    }
    // Also match multi-param lambdas like `|row, i|`
    snippet.contains(&format!("|{param},"))
}

fn resolve_piped_receiver<'a>(source: &'a str, before: usize, param: &str) -> Option<&'a str> {
    if !is_lambda_param(source, before, param) {
        return None;
    }
    let window_start = before.saturating_sub(400);
    let snippet = &source[window_start..before];
    let pipe_ix = snippet.rfind("|>")?;
    let lhs = snippet[..pipe_ix].trim_end();
    // Walk back across any chained pipes to the root identifier.
    let head = lhs.split("|>").next()?.trim();
    // Strip leading `let x = ` if present.
    let expr = head.rsplit_once('=').map_or(head, |(_, rhs)| rhs.trim());
    let ident_len = expr.find(|c: char| !is_ident(c)).unwrap_or(expr.len());
    let ident = &expr[..ident_len];
    (!ident.is_empty()).then_some(ident)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_var(name: &str, cols: &[&str]) -> Variable {
        Variable {
            name: name.into(),
            kind: "Table".into(),
            summary: format!("3 rows × {} cols", cols.len()),
            fields: cols.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn hover_returns_builtin_session_var_and_local_fn_docs() {
        let vars = vec![table_var("genes", &["gene", "chrom", "length"])];
        let src = "# Compute normalized score\nfn score_gene(g) { g }\nlet x = gc_content(dna\"GC\")\ngenes\nscore_gene(x)\n";

        let (b_md, _) = hover_markdown(src, src.find("gc_content").unwrap() + 2, &vars).unwrap();
        assert!(b_md.contains("gc_content("), "{b_md}");

        let (v_md, _) = hover_markdown(src, src.find("genes").unwrap() + 1, &vars).unwrap();
        assert!(v_md.contains("Table") && v_md.contains("chrom"), "{v_md}");

        let call_pos = src.rfind("score_gene").unwrap() + 2;
        let (f_md, _) = hover_markdown(src, call_pos, &vars).unwrap();
        assert!(f_md.contains("fn score_gene(g)"), "{f_md}");
        assert!(f_md.contains("Compute normalized score"), "{f_md}");
    }

    #[test]
    fn go_to_definition_jumps_to_local_fn_and_let_bindings() {
        let src = "let threshold = 0.05\nfn filter_hits(t) { t }\nfilter_hits(threshold)\n";
        let fn_call = src.rfind("filter_hits").unwrap() + 3;
        let (_, _, target_name) = find_definition(src, fn_call).unwrap();
        assert_eq!(&src[target_name.clone()], "filter_hits");
        assert_eq!(target_name.start, src.find("filter_hits").unwrap());

        let var_use = src.rfind("threshold").unwrap() + 2;
        let (_, _, var_target) = find_definition(src, var_use).unwrap();
        assert_eq!(&src[var_target.clone()], "threshold");
        assert_eq!(var_target.start, src.find("threshold").unwrap());
    }

    #[test]
    fn dot_completions_resolve_direct_variables_and_pipe_lambdas() {
        let vars = vec![table_var("genes", &["gene", "chrom", "length"])];

        let direct = dot_candidates("genes.ch", 8, &vars);
        assert_eq!(direct.len(), 1);
        assert_eq!(direct[0].label, "chrom");
        assert_eq!(direct[0].kind, Kind::Field);

        let pipe = "genes |> filter(|row| row.le";
        let piped = dot_candidates(pipe, pipe.len(), &vars);
        assert_eq!(piped.len(), 1);
        assert_eq!(piped[0].label, "length");

        // Unknown receiver with no variables still yields nothing.
        assert!(dot_candidates("row.len", 7, &[]).is_empty());
    }
}
