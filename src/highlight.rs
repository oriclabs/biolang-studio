//! Syntax colouring for BioLang in the editor.
//!
//! The editor asks a highlighter for styled byte ranges and nothing else, so
//! this is a small scanner rather than a grammar. It is deliberately not the
//! real lexer: `bl-lexer` rejects a half-typed string or an unknown character,
//! and source being edited is in that state most of the time. The scanner
//! never fails; anything it does not recognise is left unstyled.

use std::ops::Range;

use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
};
use gpui_kit::{Context, HighlightStyle, SharedString, Window};

pub const LANGUAGE: &str = "biolang";

/// Reserved words, from the lexer's keyword table.
pub const KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "catch", "const", "continue", "defer", "do",
    "else", "end", "enum", "fn", "for", "from", "given", "guard", "if", "impl", "import", "in",
    "into", "let", "match", "not", "or", "otherwise", "parallel", "pipeline", "retry", "return",
    "stage", "struct", "then", "trait", "try", "unless", "when", "where", "while", "with", "yield",
];

/// Prefixes that turn a string literal into a sequence or a quality string.
const BIO_PREFIXES: &[&str] = &["dna", "rna", "protein", "qual"];

#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    /// A style name the editor theme resolves, such as `keyword`.
    pub style: &'static str,
}

/// Scan `source` into styled spans, in order and without overlap.
pub fn scan(source: &str) -> Vec<Span> {
    let bytes = source.as_bytes();
    let mut spans = Vec::new();
    let mut at = 0;

    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'#' => {
                let end = line_end(bytes, at);
                spans.push(Span {
                    range: at..end,
                    style: "comment",
                });
                at = end;
            }
            b'"' => {
                let end = string_end(bytes, at, true);
                spans.push(Span {
                    range: at..end,
                    style: "string",
                });
                at = end;
            }
            b'0'..=b'9' => {
                let end = number_end(bytes, at);
                spans.push(Span {
                    range: at..end,
                    style: "number",
                });
                at = end;
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let end = word_end(bytes, at);
                let word = &source[at..end];
                // A prefix directly against a quote is part of the literal:
                // dna"ATGC", f"{x}", r"\d+".
                if bytes.get(end) == Some(&b'"') {
                    let style = if BIO_PREFIXES.contains(&word) {
                        Some(("string.special", true))
                    } else if word == "f" {
                        Some(("string", true))
                    } else if word == "r" {
                        Some(("string.regex", false))
                    } else {
                        None
                    };
                    if let Some((style, escapes)) = style {
                        let literal_end = string_end(bytes, end, escapes);
                        spans.push(Span {
                            range: at..literal_end,
                            style,
                        });
                        at = literal_end;
                        continue;
                    }
                }
                let style = if KEYWORDS.contains(&word) {
                    Some("keyword")
                } else if matches!(word, "true" | "false") {
                    Some("boolean")
                } else if word == "nil" {
                    Some("constant")
                } else if next_non_space(bytes, end) == Some(b'(') {
                    Some("function")
                } else if word.as_bytes()[0].is_ascii_uppercase() {
                    Some("type")
                } else {
                    None
                };
                if let Some(style) = style {
                    spans.push(Span {
                        range: at..end,
                        style,
                    });
                }
                at = end;
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'&' | b'|' | b'~'
            | b'^' | b'?' => {
                let mut end = at + 1;
                while end < bytes.len()
                    && matches!(
                        bytes[end],
                        b'+' | b'-'
                            | b'*'
                            | b'/'
                            | b'%'
                            | b'='
                            | b'<'
                            | b'>'
                            | b'!'
                            | b'&'
                            | b'|'
                            | b'~'
                            | b'^'
                            | b'?'
                    )
                {
                    end += 1;
                }
                spans.push(Span {
                    range: at..end,
                    style: "operator",
                });
                at = end;
            }
            // Everything else, including the bytes of non-ASCII characters,
            // is unstyled. Every span above starts and ends on an ASCII byte,
            // so no span can split a character.
            _ => at += 1,
        }
    }
    spans
}

fn line_end(bytes: &[u8], from: usize) -> usize {
    bytes[from..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(bytes.len(), |offset| from + offset)
}

/// End of the string literal whose opening quote is at `quote`. An unclosed
/// literal ends at the end of its line, so one missing quote does not turn the
/// rest of the file into a string while it is being typed.
fn string_end(bytes: &[u8], quote: usize, escapes: bool) -> usize {
    if bytes[quote..].starts_with(b"\"\"\"") {
        let body = quote + 3;
        return find(bytes, body, b"\"\"\"").map_or(bytes.len(), |close| close + 3);
    }
    let mut at = quote + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => return at + 1,
            b'\n' => return at,
            b'\\' if escapes && at + 1 < bytes.len() && bytes[at + 1] != b'\n' => at += 2,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset)
}

fn number_end(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'0'..=b'9' | b'_' | b'a'..=b'z' | b'A'..=b'Z' => at += 1,
            // A dot belongs to the number only when a digit follows, which
            // keeps `1..10` a range and `x.0` a field access.
            b'.' if bytes.get(at + 1).is_some_and(u8::is_ascii_digit) => at += 1,
            _ => break,
        }
    }
    at
}

fn word_end(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
        at += 1;
    }
    at
}

fn next_non_space(bytes: &[u8], from: usize) -> Option<u8> {
    bytes[from..]
        .iter()
        .copied()
        .find(|byte| *byte != b' ' && *byte != b'\t')
}

/// The editor-facing highlighter: rescans on every change.
///
/// A full rescan is linear and the editor refuses files over a few megabytes,
/// so there is no incremental state to get wrong.
pub struct Highlighter {
    spans: Vec<Span>,
}

impl Highlighter {
    pub fn new() -> Self {
        Self { spans: Vec::new() }
    }
}

impl InputHighlighter for Highlighter {
    fn language(&self) -> SharedString {
        LANGUAGE.into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.spans = scan(&text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        cover(&self.spans, range)
            .into_iter()
            .map(|(range, style)| {
                let style = style
                    .and_then(|name| resolver.style(name))
                    .unwrap_or_default();
                (range, style)
            })
            .collect()
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// Runs that cover `range` exactly: each span clipped to it, with the gaps
/// between spans filled by unstyled runs. The editor requires full coverage.
fn cover(spans: &[Span], range: &Range<usize>) -> Vec<(Range<usize>, Option<&'static str>)> {
    let mut runs = Vec::new();
    let mut at = range.start;
    let first = spans.partition_point(|span| span.range.end <= range.start);
    for span in &spans[first..] {
        if span.range.start >= range.end {
            break;
        }
        let start = span.range.start.max(range.start);
        let end = span.range.end.min(range.end);
        if start > at {
            runs.push((at..start, None));
        }
        runs.push((start..end, Some(span.style)));
        at = end;
    }
    if at < range.end {
        runs.push((at..range.end, None));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styled(source: &str) -> Vec<(&str, &'static str)> {
        scan(source)
            .into_iter()
            .map(|span| (&source[span.range], span.style))
            .collect()
    }

    #[test]
    fn colours_a_typical_pipeline() {
        assert_eq!(
            styled("let seq = dna\"ATGC\" # demo\nseq |> gc_content() > 0.5"),
            [
                ("let", "keyword"),
                ("=", "operator"),
                ("dna\"ATGC\"", "string.special"),
                ("# demo", "comment"),
                ("|>", "operator"),
                ("gc_content", "function"),
                (">", "operator"),
                ("0.5", "number"),
            ]
        );
    }

    #[test]
    fn keeps_ranges_and_field_access_out_of_numbers() {
        assert_eq!(
            styled("1..10"),
            [("1", "number"), ("10", "number")]
        );
        assert_eq!(styled("1_000.25e3"), [("1_000.25e3", "number")]);
    }

    #[test]
    fn an_unclosed_string_stops_at_the_end_of_its_line() {
        assert_eq!(
            styled("let a = \"open\nlet b = 1"),
            [
                ("let", "keyword"),
                ("=", "operator"),
                ("\"open", "string"),
                ("let", "keyword"),
                ("=", "operator"),
                ("1", "number"),
            ]
        );
    }

    #[test]
    fn handles_escapes_raw_strings_and_literals() {
        assert_eq!(styled(r#""a\"b" x"#), [(r#""a\"b""#, "string")]);
        assert_eq!(styled(r#"r"\d+" x"#), [(r#"r"\d+""#, "string.regex")]);
        assert_eq!(
            styled("f\"{x}\" true nil Table"),
            [
                ("f\"{x}\"", "string"),
                ("true", "boolean"),
                ("nil", "constant"),
                ("Table", "type"),
            ]
        );
    }

    #[test]
    fn never_splits_a_non_ascii_character() {
        let source = "let µ = \"β-actin\" # café";
        for span in scan(source) {
            assert!(source.is_char_boundary(span.range.start));
            assert!(source.is_char_boundary(span.range.end));
        }
    }

    #[test]
    fn cover_fills_gaps_and_clips_to_the_range() {
        let spans = scan("let x = 1");
        // "let x = 1": let 0..3, = 6..7, 1 8..9
        assert_eq!(
            cover(&spans, &(1..8)),
            [
                (1..3, Some("keyword")),
                (3..6, None),
                (6..7, Some("operator")),
                (7..8, None),
            ]
        );
        assert_eq!(cover(&spans, &(3..6)), [(3..6, None)]);
        assert_eq!(cover(&[], &(0..4)), [(0..4, None)]);
    }
}
