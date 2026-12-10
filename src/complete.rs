//! What the editor offers while typing.
//!
//! Builtins and keywords come from `bl-language`, the services the LSP and the
//! browser editors share. The studio adds the two things only it knows: the
//! names already in the document, and the variables alive in the session.

use std::collections::HashSet;

/// Suggestions shown at once.
const MAX_CANDIDATES: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// A variable alive in the session.
    Variable,
    /// A column or record field offered after `.`.
    Field,
    /// A name that appears in the document.
    Name,
    Function,
    Keyword,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub kind: Kind,
    pub detail: String,
    pub documentation: Option<String>,
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// Where the word being typed at `offset` begins.
pub fn prefix_start(source: &str, offset: usize) -> usize {
    let offset = offset.min(source.len());
    let word: usize = source[..offset]
        .chars()
        .rev()
        .take_while(|character| is_word(*character))
        .map(char::len_utf8)
        .sum();
    offset - word
}

/// Suggestions for the word ending at byte `offset`, including dot-completions
/// over live session table columns and record fields.
pub fn candidates_with_vars(
    source: &str,
    offset: usize,
    variables: &[crate::session::Variable],
) -> Vec<Candidate> {
    let offset = offset.min(source.len());
    let start = prefix_start(source, offset);
    if source[..start].ends_with('.') {
        return crate::editor_lsp::dot_candidates(source, offset, variables);
    }
    let pairs: Vec<(String, String)> = variables
        .iter()
        .map(|v| (v.name.clone(), format!("{} {}", v.kind, v.summary)))
        .collect();
    candidates(source, offset, &pairs)
}

/// Suggestions for the word ending at byte `offset`. `variables` are the
/// session's, as (name, description).
///
/// Session variables come first, then names from the document, then builtins
/// and keywords: the nearer a name is to the work in hand, the likelier it is
/// the one wanted. Nothing is offered inside a string or comment, or after a
/// dot, where the valid names are fields this cannot know.
pub fn candidates(source: &str, offset: usize, variables: &[(String, String)]) -> Vec<Candidate> {
    let offset = offset.min(source.len());
    let start = prefix_start(source, offset);
    let prefix = &source[start..offset];
    if source[..start].ends_with('.') || prefix.starts_with(|first: char| first.is_ascii_digit()) {
        return Vec::new();
    }
    let spans = crate::highlight::scan(source);
    let in_text = spans.iter().any(|span| {
        (span.style == "comment" || span.style.starts_with("string"))
            && span.range.start < offset
            && offset <= span.range.end
    });
    if in_text {
        return Vec::new();
    }

    let wanted = prefix.to_lowercase();
    let matches = |name: &str| name.to_lowercase().starts_with(&wanted);
    let mut seen = HashSet::new();
    let mut found = Vec::new();

    for (name, description) in variables {
        if matches(name) && seen.insert(name.clone()) {
            found.push(Candidate {
                label: name.clone(),
                kind: Kind::Variable,
                detail: description.clone(),
                documentation: None,
            });
        }
    }

    // Names in the document, outside strings and comments, other than the one
    // being typed.
    let mut names = Vec::new();
    let mut position = 0;
    let mut skipped = spans
        .iter()
        .filter(|span| span.style == "comment" || span.style.starts_with("string"))
        .peekable();
    while position < source.len() {
        if let Some(span) = skipped.peek() {
            if position >= span.range.start {
                position = position.max(span.range.end);
                skipped.next();
                continue;
            }
        }
        let limit = skipped.peek().map_or(source.len(), |span| span.range.start);
        let rest = &source[position..limit];
        let Some(first) = rest.find(is_word) else {
            position = limit;
            continue;
        };
        let word_start = position + first;
        let length = source[word_start..limit]
            .find(|character: char| !is_word(character))
            .unwrap_or(limit - word_start);
        let word = &source[word_start..word_start + length];
        position = word_start + length;
        let being_typed = word_start == start;
        if !being_typed && !word.starts_with(|first: char| first.is_ascii_digit()) {
            names.push(word);
        }
    }

    // Empty prefix (Ctrl+Space on a blank spot): variables and document names
    // only. Listing a thousand builtins there helps nobody.
    let language = if prefix.is_empty() {
        Vec::new()
    } else {
        bl_language::completions(prefix)
    };
    let reserved: HashSet<&str> = language.iter().map(|item| item.label.as_str()).collect();
    for name in names {
        if matches(name)
            && !reserved.contains(name)
            && !crate::highlight::KEYWORDS.contains(&name)
            && seen.insert(name.to_string())
        {
            found.push(Candidate {
                label: name.to_string(),
                kind: Kind::Name,
                detail: "in this file".to_string(),
                documentation: None,
            });
        }
    }

    for item in &language {
        if !seen.insert(item.label.clone()) {
            continue;
        }
        let is_keyword = item.kind == "keyword";
        // The reference has real parameter names and a summary where the
        // language service only knows how many arguments there are.
        let described = (!is_keyword)
            .then(|| {
                crate::library::builtins()
                    .binary_search_by(|builtin| builtin.name.as_str().cmp(item.label.as_str()))
                    .ok()
                    .map(|index| &crate::library::builtins()[index])
            })
            .flatten();
        found.push(Candidate {
            label: item.label.clone(),
            kind: if is_keyword { Kind::Keyword } else { Kind::Function },
            detail: described.map_or_else(|| item.detail.clone(), |builtin| builtin.signature.clone()),
            documentation: described.map(|builtin| builtin.summary.clone()),
        });
    }

    found.truncate(MAX_CANDIDATES);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(source: &str, variables: &[(String, String)]) -> Vec<String> {
        candidates(source, source.len(), variables)
            .into_iter()
            .map(|candidate| candidate.label)
            .collect()
    }

    #[test]
    fn finds_where_the_word_starts() {
        assert_eq!(prefix_start("let x = gc_co", 13), 8);
        assert_eq!(prefix_start("x |> ", 5), 5);
        assert_eq!(prefix_start("", 0), 0);
    }

    #[test]
    fn session_variables_come_before_document_names_and_builtins() {
        let variables = vec![("reads".to_string(), "Table 10 rows".to_string())];
        let found = candidates("let read_depth = 3\nrea", 22, &variables);
        let order: Vec<&str> = found.iter().map(|c| c.label.as_str()).collect();
        let position = |label: &str| order.iter().position(|found| *found == label);
        assert_eq!(position("reads"), Some(0));
        assert_eq!(position("read_depth"), Some(1));
        assert!(position("read_csv").is_some_and(|index| index > 1));
        assert_eq!(found[0].kind, Kind::Variable);
        assert_eq!(found[1].kind, Kind::Name);
    }

    #[test]
    fn builtins_carry_their_signature_and_keywords_are_offered() {
        let found = candidates("gc_cont", 7, &[]);
        let builtin = found.iter().find(|c| c.label == "gc_content").unwrap();
        assert_eq!(builtin.kind, Kind::Function);
        assert!(builtin.detail.starts_with("gc_content("));

        assert!(labels("whi", &[]).contains(&"while".to_string()));
    }

    #[test]
    fn the_word_being_typed_is_not_offered_back() {
        assert!(!labels("let total = 1\ntot", &[]).contains(&"tot".to_string()));
        assert!(labels("let total = 1\ntot", &[]).contains(&"total".to_string()));
    }

    #[test]
    fn nothing_is_offered_in_strings_comments_or_after_a_dot() {
        assert!(labels("let s = \"rea", &[]).is_empty());
        assert!(labels("# rea", &[]).is_empty());
        assert!(labels("row.len", &[]).is_empty());
        assert!(labels("let n = 12", &[]).is_empty());
    }

    #[test]
    fn names_inside_strings_and_comments_are_not_document_names() {
        let source = "# sample_note\nlet s = \"sample_text\"\nlet sample_id = 1\nsam";
        let found = labels(source, &[]);
        assert!(found.contains(&"sample_id".to_string()));
        assert!(!found.contains(&"sample_note".to_string()));
        assert!(!found.contains(&"sample_text".to_string()));
    }

    #[test]
    fn an_empty_prefix_lists_only_what_is_near() {
        let variables = vec![("genes".to_string(), "Table".to_string())];
        let found = candidates("let depth = 2\n", 14, &variables);
        let order: Vec<&str> = found.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(order, ["genes", "depth"]);
    }
}
