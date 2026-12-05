//! Editor intelligence for BioLang scripts and notebook cells:
//! - Hover documentation (builtins, live session variables & columns, local definitions)
//! - Go-to-Definition (`fn`, `let`, `const`, `pipeline`, `struct`, `enum`)
//! - Dot completions for live `Table` columns and `Record` keys (including pipe lambdas)

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bl_core::ast::{Expr, Program, RecordEntry, Stmt, StringPart};
use bl_core::span::Spanned;
use bl_core::value::Arity;

use crate::complete::{prefix_start, Candidate, Kind};
use crate::session::Variable;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticWarning {
    pub start: usize,
    pub end: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceDefinition {
    pub path: PathBuf,
    pub full_range: Range<usize>,
    pub name_range: Range<usize>,
}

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

/// Search workspace `.bl` files for a top-level definition of `symbol` when it
/// is not defined in the current file. Checks `import`ed files first, then
/// sibling `.bl` files up to a safe file limit.
pub fn find_workspace_definition(
    root: &Path,
    current_path: Option<&Path>,
    source: &str,
    symbol: &str,
) -> Option<WorkspaceDefinition> {
    let mut candidates = Vec::new();
    let base_dir = current_path
        .and_then(Path::parent)
        .unwrap_or(root);

    // 1. Prioritize explicitly imported local modules (`import "foo.bl"` / `from "foo" import ...`).
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("import ") || trimmed.starts_with("from ") {
            if let Some(quoted) = extract_first_quoted(trimmed) {
                let mut rel = base_dir.join(quoted);
                if !rel.exists() && rel.extension().is_none() {
                    rel.set_extension("bl");
                }
                if rel.is_file() {
                    candidates.push(rel);
                }
            }
        }
    }

    // 2. Bounded scan of `.bl` files in the workspace.
    collect_bl_files(root, &mut candidates, 200);

    let mut seen = HashSet::new();
    for path in candidates {
        if current_path.is_some_and(|cur| cur == path) || !seen.insert(path.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let defs = scan_definitions(&text);
        if let Some(def) = defs
            .into_iter()
            .find(|d| d.name == symbol && matches!(d.kind, "fn" | "pipeline" | "struct" | "enum" | "const" | "let"))
        {
            return Some(WorkspaceDefinition {
                path,
                full_range: def.full_range,
                name_range: def.name_range,
            });
        }
    }
    None
}

fn extract_first_quoted(line: &str) -> Option<&str> {
    let start = line.find('"')? + 1;
    let end = line[start..].find('"')?;
    Some(&line[start..start + end])
}

fn collect_bl_files(dir: &Path, out: &mut Vec<PathBuf>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        if out.len() >= limit {
            return;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || matches!(name.as_ref(), "target" | "node_modules" | "__pycache__") {
            continue;
        }
        if path.is_dir() {
            subdirs.push(path);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("bl"))
        {
            out.push(path);
        }
    }
    for sub in subdirs {
        collect_bl_files(&sub, out, limit);
    }
}

/// Convert a byte offset in `source` to 1-based `(line, col)`.
pub fn line_col_of(source: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(source.len());
    let before = &source[..offset];
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = before
        .rsplit_once('\n')
        .map_or(before.chars().count(), |(_, tail)| tail.chars().count());
    (line, col)
}

fn builtin_arities() -> &'static HashMap<String, Arity> {
    static ARITIES: OnceLock<HashMap<String, Arity>> = OnceLock::new();
    ARITIES.get_or_init(|| bl_runtime::builtins::all_builtin_arities().into_iter().collect())
}

/// Produce low-noise semantic warnings for a BioLang script:
/// - Builtin arity mismatches (pipe-aware, skips named/spread args and shadowed names)
/// - Duplicate top-level `fn`/`pipeline`/`struct`/`enum`/`const` declarations
/// - Unused local `let` bindings inside `fn` bodies (ignoring `_`-prefixed names)
pub fn semantic_warnings(source: &str) -> Vec<SemanticWarning> {
    let Ok(tokens) = bl_lexer::Lexer::new(source).tokenize() else {
        return Vec::new();
    };
    let Ok(parsed) = bl_parser::Parser::new(tokens).parse() else {
        return Vec::new();
    };
    if parsed.has_errors() {
        return Vec::new();
    }
    analyze_program(&parsed.program)
}

fn analyze_program(program: &Program) -> Vec<SemanticWarning> {
    let mut warnings = Vec::new();
    let mut shadowed: HashSet<String> = HashSet::new();
    let mut top_defs: HashSet<String> = HashSet::new();

    for stmt in &program.stmts {
        match &stmt.node {
            Stmt::Fn { name, .. }
            | Stmt::Pipeline { name, .. }
            | Stmt::Struct { name, .. }
            | Stmt::Enum { name, .. }
            | Stmt::Const { name, .. } => {
                shadowed.insert(name.clone());
                if !top_defs.insert(name.clone()) {
                    warnings.push(SemanticWarning {
                        start: stmt.span.start,
                        end: stmt.span.end.max(stmt.span.start + 1),
                        message: format!("duplicate definition of '{name}'"),
                    });
                }
            }
            Stmt::Let { name, .. } => {
                shadowed.insert(name.clone());
            }
            _ => {}
        }
    }

    for stmt in &program.stmts {
        check_stmt_arities(stmt, &shadowed, &mut warnings);
        if let Stmt::Fn { body, .. } = &stmt.node {
            check_unused_locals(body, &mut warnings);
        }
    }

    warnings
}

fn check_unused_locals(body: &[Spanned<Stmt>], warnings: &mut Vec<SemanticWarning>) {
    let mut locals: Vec<(String, usize, usize, usize)> = Vec::new();
    for (idx, stmt) in body.iter().enumerate() {
        if let Stmt::Let { name, .. } = &stmt.node {
            if !name.starts_with('_') {
                locals.push((name.clone(), idx, stmt.span.start, stmt.span.end));
            }
        }
    }
    if locals.is_empty() {
        return;
    }
    for (name, def_idx, start, end) in locals {
        let mut used = false;
        for later in &body[def_idx + 1..] {
            if stmt_mentions(later, &name) {
                used = true;
                break;
            }
        }
        if !used {
            warnings.push(SemanticWarning {
                start,
                end: end.max(start + 1),
                message: format!("unused local variable '{name}' (prefix with _{name} to silence)"),
            });
        }
    }
}

fn stmt_mentions(stmt: &Spanned<Stmt>, target: &str) -> bool {
    match &stmt.node {
        Stmt::Let { value, .. } | Stmt::Const { value, .. } => expr_mentions(value, target),
        Stmt::Assign { name, value } | Stmt::NilAssign { name, value } => {
            name == target || expr_mentions(value, target)
        }
        Stmt::IndexAssign { name, index, value } => {
            name == target || expr_mentions(index, target) || expr_mentions(value, target)
        }
        Stmt::Expr(e) | Stmt::Yield(e) | Stmt::Defer(e) => expr_mentions(e, target),
        Stmt::Return(opt) => opt.as_ref().is_some_and(|e| expr_mentions(e, target)),
        Stmt::Assert { condition, message } => {
            expr_mentions(condition, target)
                || message.as_ref().is_some_and(|m| expr_mentions(m, target))
        }
        Stmt::For {
            iter,
            when_guard,
            body,
            else_body,
            ..
        } => {
            expr_mentions(iter, target)
                || when_guard.as_ref().is_some_and(|g| expr_mentions(g, target))
                || body.iter().any(|s| stmt_mentions(s, target))
                || else_body
                    .as_ref()
                    .is_some_and(|b| b.iter().any(|s| stmt_mentions(s, target)))
        }
        Stmt::ParallelFor { iter, body, .. } => {
            expr_mentions(iter, target) || body.iter().any(|s| stmt_mentions(s, target))
        }
        Stmt::While { condition, body } | Stmt::Unless { condition, body } => {
            expr_mentions(condition, target) || body.iter().any(|s| stmt_mentions(s, target))
        }
        Stmt::Guard {
            condition,
            else_body,
        } => expr_mentions(condition, target) || else_body.iter().any(|s| stmt_mentions(s, target)),
        Stmt::With { expr, body } => {
            expr_mentions(expr, target) || body.iter().any(|s| stmt_mentions(s, target))
        }
        Stmt::DestructLet { value, .. } => expr_mentions(value, target),
        Stmt::Fn { body, where_clause, .. } => {
            where_clause.as_ref().is_some_and(|w| expr_mentions(w, target))
                || body.iter().any(|s| stmt_mentions(s, target))
        }
        Stmt::Pipeline { body, .. } => body.iter().any(|s| stmt_mentions(s, target)),
        Stmt::Stage { expr, .. } => expr_mentions(expr, target),
        Stmt::Impl { methods, .. } => methods.iter().any(|s| stmt_mentions(s, target)),
        Stmt::Break
        | Stmt::Continue
        | Stmt::Import { .. }
        | Stmt::FromImport { .. }
        | Stmt::Enum { .. }
        | Stmt::Struct { .. }
        | Stmt::Trait { .. }
        | Stmt::TypeAlias { .. } => false,
    }
}

fn expr_mentions(expr: &Spanned<Expr>, target: &str) -> bool {
    match &expr.node {
        Expr::Ident(name) => name == target,
        Expr::Unary { expr, .. }
        | Expr::Formula(expr)
        | Expr::Await(expr)
        | Expr::TypeCast { expr, .. } => expr_mentions(expr, target),
        Expr::Binary { left, right, .. }
        | Expr::Pipe { left, right }
        | Expr::TapPipe { left, right }
        | Expr::NullCoalesce { left, right }
        | Expr::In { left, right, .. } => {
            expr_mentions(left, target) || expr_mentions(right, target)
        }
        Expr::PipeInto { value, name } => name == target || expr_mentions(value, target),
        Expr::ThenPipe { left, right, .. } => {
            expr_mentions(left, target) || expr_mentions(right, target)
        }
        Expr::Call { callee, args } => {
            expr_mentions(callee, target) || args.iter().any(|a| expr_mentions(&a.value, target))
        }
        Expr::Field { object, .. } => expr_mentions(object, target),
        Expr::Index { object, index } => {
            expr_mentions(object, target) || expr_mentions(index, target)
        }
        Expr::Slice {
            object,
            start,
            end,
            step,
        } => {
            expr_mentions(object, target)
                || start.as_ref().is_some_and(|e| expr_mentions(e, target))
                || end.as_ref().is_some_and(|e| expr_mentions(e, target))
                || step.as_ref().is_some_and(|e| expr_mentions(e, target))
        }
        Expr::Lambda { body, .. } => expr_mentions(body, target),
        Expr::Block(stmts) | Expr::DoBlock { body: stmts, .. } => {
            stmts.iter().any(|s| stmt_mentions(s, target))
        }
        Expr::If {
            condition,
            then_body,
            else_body,
        } => {
            expr_mentions(condition, target)
                || then_body.iter().any(|s| stmt_mentions(s, target))
                || else_body
                    .as_ref()
                    .is_some_and(|b| b.iter().any(|s| stmt_mentions(s, target)))
        }
        Expr::List(items) | Expr::SetLiteral(items) | Expr::TupleLit(items) => {
            items.iter().any(|e| expr_mentions(e, target))
        }
        Expr::Record(entries) => entries.iter().any(|e| match e {
            RecordEntry::Field(_, v) | RecordEntry::Spread(v) => expr_mentions(v, target),
        }),
        Expr::StructLit { fields, .. } => fields.iter().any(|(_, v)| expr_mentions(v, target)),
        Expr::Match { expr, arms } => {
            expr_mentions(expr, target)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(|g| expr_mentions(g, target))
                        || expr_mentions(&arm.body, target)
                })
        }
        Expr::TryCatch {
            body, catch_body, ..
        } => {
            body.iter().any(|s| stmt_mentions(s, target))
                || catch_body.iter().any(|s| stmt_mentions(s, target))
        }
        Expr::StringInterp(parts) => parts.iter().any(|p| match p {
            StringPart::Lit(_) => false,
            StringPart::Expr(e) | StringPart::Formatted(e, _) => expr_mentions(e, target),
        }),
        Expr::Range { start, end, .. } => {
            expr_mentions(start, target) || expr_mentions(end, target)
        }
        Expr::ListComp {
            expr,
            iter,
            condition,
            ..
        } => {
            expr_mentions(expr, target)
                || expr_mentions(iter, target)
                || condition.as_ref().is_some_and(|c| expr_mentions(c, target))
        }
        Expr::MapComp {
            key,
            value,
            iter,
            condition,
            ..
        } => {
            expr_mentions(key, target)
                || expr_mentions(value, target)
                || expr_mentions(iter, target)
                || condition.as_ref().is_some_and(|c| expr_mentions(c, target))
        }
        Expr::Ternary {
            value,
            condition,
            else_value,
        } => {
            expr_mentions(value, target)
                || expr_mentions(condition, target)
                || expr_mentions(else_value, target)
        }
        Expr::ChainedCmp { operands, .. } => operands.iter().any(|e| expr_mentions(e, target)),
        Expr::Given { arms, otherwise } => {
            arms.iter()
                .any(|(c, v)| expr_mentions(c, target) || expr_mentions(v, target))
                || otherwise.as_ref().is_some_and(|o| expr_mentions(o, target))
        }
        Expr::Retry { count, delay, body } => {
            expr_mentions(count, target)
                || delay.as_ref().is_some_and(|d| expr_mentions(d, target))
                || body.iter().any(|s| stmt_mentions(s, target))
        }
        Expr::Nil
        | Expr::Bool(_)
        | Expr::Int(_)
        | Expr::Float(_)
        | Expr::Str(_)
        | Expr::DnaLit(_)
        | Expr::RnaLit(_)
        | Expr::ProteinLit(_)
        | Expr::QualLit(_)
        | Expr::Regex { .. } => false,
    }
}

fn check_stmt_arities(
    stmt: &Spanned<Stmt>,
    shadowed: &HashSet<String>,
    warnings: &mut Vec<SemanticWarning>,
) {
    match &stmt.node {
        Stmt::Let { value, .. }
        | Stmt::Const { value, .. }
        | Stmt::Assign { value, .. }
        | Stmt::NilAssign { value, .. }
        | Stmt::DestructLet { value, .. } => check_expr_arities(value, false, shadowed, warnings),
        Stmt::IndexAssign { index, value, .. } => {
            check_expr_arities(index, false, shadowed, warnings);
            check_expr_arities(value, false, shadowed, warnings);
        }
        Stmt::Expr(e) | Stmt::Yield(e) | Stmt::Defer(e) | Stmt::Stage { expr: e, .. } => {
            check_expr_arities(e, false, shadowed, warnings);
        }
        Stmt::Return(Some(e)) => check_expr_arities(e, false, shadowed, warnings),
        Stmt::Assert { condition, message } => {
            check_expr_arities(condition, false, shadowed, warnings);
            if let Some(m) = message {
                check_expr_arities(m, false, shadowed, warnings);
            }
        }
        Stmt::Fn { body, where_clause, .. } => {
            if let Some(w) = where_clause {
                check_expr_arities(w, false, shadowed, warnings);
            }
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Stmt::Pipeline { body, .. } | Stmt::Impl { methods: body, .. } => {
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Stmt::For {
            iter,
            when_guard,
            body,
            else_body,
            ..
        } => {
            check_expr_arities(iter, false, shadowed, warnings);
            if let Some(g) = when_guard {
                check_expr_arities(g, false, shadowed, warnings);
            }
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
            if let Some(eb) = else_body {
                for s in eb {
                    check_stmt_arities(s, shadowed, warnings);
                }
            }
        }
        Stmt::ParallelFor { iter, body, .. } => {
            check_expr_arities(iter, false, shadowed, warnings);
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Stmt::While { condition, body } | Stmt::Unless { condition, body } => {
            check_expr_arities(condition, false, shadowed, warnings);
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Stmt::Guard {
            condition,
            else_body,
        } => {
            check_expr_arities(condition, false, shadowed, warnings);
            for s in else_body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Stmt::With { expr, body } => {
            check_expr_arities(expr, false, shadowed, warnings);
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        _ => {}
    }
}

fn check_expr_arities(
    expr: &Spanned<Expr>,
    piped: bool,
    shadowed: &HashSet<String>,
    warnings: &mut Vec<SemanticWarning>,
) {
    match &expr.node {
        Expr::Pipe { left, right } | Expr::TapPipe { left, right } => {
            check_expr_arities(left, false, shadowed, warnings);
            check_expr_arities(right, true, shadowed, warnings);
        }
        Expr::Call { callee, args } => {
            if let Expr::Ident(name) = &callee.node {
                let has_dynamic = args.iter().any(|a| a.spread || a.name.is_some());
                if !has_dynamic && !shadowed.contains(name) {
                    if let Some(arity) = builtin_arities().get(name) {
                        let actual = args.len() + usize::from(piped);
                        if let Some(expected) = arity_mismatch(arity, actual) {
                            warnings.push(SemanticWarning {
                                start: callee.span.start,
                                end: callee.span.end.max(callee.span.start + 1),
                                message: format!("{name}() expects {expected}, got {actual}"),
                            });
                        }
                    }
                }
            } else {
                check_expr_arities(callee, false, shadowed, warnings);
            }
            for arg in args {
                check_expr_arities(&arg.value, false, shadowed, warnings);
            }
        }
        Expr::Unary { expr, .. }
        | Expr::Formula(expr)
        | Expr::Await(expr)
        | Expr::TypeCast { expr, .. }
        | Expr::PipeInto { value: expr, .. } => check_expr_arities(expr, false, shadowed, warnings),
        Expr::Binary { left, right, .. }
        | Expr::NullCoalesce { left, right }
        | Expr::In { left, right, .. }
        | Expr::ThenPipe { left, right, .. } => {
            check_expr_arities(left, false, shadowed, warnings);
            check_expr_arities(right, false, shadowed, warnings);
        }
        Expr::Field { object, .. } => check_expr_arities(object, false, shadowed, warnings),
        Expr::Index { object, index } => {
            check_expr_arities(object, false, shadowed, warnings);
            check_expr_arities(index, false, shadowed, warnings);
        }
        Expr::Slice {
            object,
            start,
            end,
            step,
        } => {
            check_expr_arities(object, false, shadowed, warnings);
            for opt in [start, end, step].into_iter().flatten() {
                check_expr_arities(opt, false, shadowed, warnings);
            }
        }
        Expr::Lambda { body, .. } => check_expr_arities(body, false, shadowed, warnings),
        Expr::Block(stmts) | Expr::DoBlock { body: stmts, .. } => {
            for s in stmts {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Expr::If {
            condition,
            then_body,
            else_body,
        } => {
            check_expr_arities(condition, false, shadowed, warnings);
            for s in then_body {
                check_stmt_arities(s, shadowed, warnings);
            }
            if let Some(eb) = else_body {
                for s in eb {
                    check_stmt_arities(s, shadowed, warnings);
                }
            }
        }
        Expr::List(items) | Expr::SetLiteral(items) | Expr::TupleLit(items) => {
            for e in items {
                check_expr_arities(e, false, shadowed, warnings);
            }
        }
        Expr::Record(entries) => {
            for e in entries {
                match e {
                    RecordEntry::Field(_, v) | RecordEntry::Spread(v) => {
                        check_expr_arities(v, false, shadowed, warnings);
                    }
                }
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, v) in fields {
                check_expr_arities(v, false, shadowed, warnings);
            }
        }
        Expr::Match { expr, arms } => {
            check_expr_arities(expr, false, shadowed, warnings);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    check_expr_arities(g, false, shadowed, warnings);
                }
                check_expr_arities(&arm.body, false, shadowed, warnings);
            }
        }
        Expr::TryCatch {
            body, catch_body, ..
        } => {
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
            for s in catch_body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        Expr::StringInterp(parts) => {
            for p in parts {
                if let StringPart::Expr(e) | StringPart::Formatted(e, _) = p {
                    check_expr_arities(e, false, shadowed, warnings);
                }
            }
        }
        Expr::Range { start, end, .. } => {
            check_expr_arities(start, false, shadowed, warnings);
            check_expr_arities(end, false, shadowed, warnings);
        }
        Expr::ListComp {
            expr,
            iter,
            condition,
            ..
        } => {
            check_expr_arities(expr, false, shadowed, warnings);
            check_expr_arities(iter, false, shadowed, warnings);
            if let Some(c) = condition {
                check_expr_arities(c, false, shadowed, warnings);
            }
        }
        Expr::MapComp {
            key,
            value,
            iter,
            condition,
            ..
        } => {
            check_expr_arities(key, false, shadowed, warnings);
            check_expr_arities(value, false, shadowed, warnings);
            check_expr_arities(iter, false, shadowed, warnings);
            if let Some(c) = condition {
                check_expr_arities(c, false, shadowed, warnings);
            }
        }
        Expr::Ternary {
            value,
            condition,
            else_value,
        } => {
            check_expr_arities(value, false, shadowed, warnings);
            check_expr_arities(condition, false, shadowed, warnings);
            check_expr_arities(else_value, false, shadowed, warnings);
        }
        Expr::ChainedCmp { operands, .. } => {
            for e in operands {
                check_expr_arities(e, false, shadowed, warnings);
            }
        }
        Expr::Given { arms, otherwise } => {
            for (c, v) in arms {
                check_expr_arities(c, false, shadowed, warnings);
                check_expr_arities(v, false, shadowed, warnings);
            }
            if let Some(o) = otherwise {
                check_expr_arities(o, false, shadowed, warnings);
            }
        }
        Expr::Retry { count, delay, body } => {
            check_expr_arities(count, false, shadowed, warnings);
            if let Some(d) = delay {
                check_expr_arities(d, false, shadowed, warnings);
            }
            for s in body {
                check_stmt_arities(s, shadowed, warnings);
            }
        }
        _ => {}
    }
}

fn arity_mismatch(arity: &Arity, actual: usize) -> Option<String> {
    match *arity {
        Arity::Exact(n) if actual != n => Some(format!(
            "{n} {}",
            if n == 1 { "argument" } else { "arguments" }
        )),
        Arity::Range(min, max) if actual < min || actual > max => {
            Some(format!("{min}–{max} arguments"))
        }
        Arity::AtLeast(min) if actual < min => Some(format!(
            "at least {min} {}",
            if min == 1 { "argument" } else { "arguments" }
        )),
        _ => None,
    }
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

    #[test]
    fn semantic_warnings_catch_arity_duplicates_and_unused_locals_with_pipe_awareness() {
        let src = r#"
fn helper(x) {
    let dead = x + 1
    let _ignored = x + 2
    x * 2
}
fn helper(y) { y }
let s = dna"ATGC"
let bad = gc_content()
let ok_pipe = s |> gc_content()
"#;
        let warns = semantic_warnings(src);
        assert!(
            warns.iter().any(|w| w.message.contains("unused local variable 'dead'")),
            "{warns:?}"
        );
        assert!(
            !warns.iter().any(|w| w.message.contains("_ignored")),
            "{warns:?}"
        );
        assert!(
            warns.iter().any(|w| w.message.contains("duplicate definition of 'helper'")),
            "{warns:?}"
        );
        assert!(
            warns.iter().any(|w| w.message.contains("gc_content() expects")),
            "{warns:?}"
        );
        // Piped `s |> gc_content()` provides 1 implicit arg, so only 1 gc_content warning!
        assert_eq!(
            warns.iter().filter(|w| w.message.contains("gc_content()")).count(),
            1,
            "{warns:?}"
        );
    }

    #[test]
    fn cross_file_definition_finds_symbols_in_imported_workspace_files() {
        let dir = std::env::temp_dir().join(format!("biolang-lsp-xref-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let lib_file = dir.join("utils.bl");
        std::fs::write(&lib_file, "fn normalize_counts(tbl) { tbl }\n").unwrap();
        let main_file = dir.join("main.bl");
        let main_src = "import \"utils.bl\"\nnormalize_counts(data)\n";
        std::fs::write(&main_file, main_src).unwrap();

        let found = find_workspace_definition(&dir, Some(&main_file), main_src, "normalize_counts")
            .expect("should resolve cross-file definition");
        assert_eq!(found.path, lib_file);
        assert_eq!(&"fn normalize_counts(tbl) { tbl }\n"[found.name_range], "normalize_counts");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
