//! Choosing what Ctrl+Enter runs when nothing is selected.
//!
//! The unit is the whole top-level statement under the cursor, not the line: a
//! pipeline written over five lines is one thing to run, wherever in it the
//! cursor sits. After it runs the cursor moves to the next statement, so
//! pressing Ctrl+Enter repeatedly steps through a script.

use std::ops::Range;

use bl_lexer::Lexer;
use bl_parser::Parser;

#[derive(Debug, PartialEq)]
pub struct Step {
    /// Bytes of the source to run. Empty when the cursor is past the last
    /// statement.
    pub run: Range<usize>,
    /// Where the cursor goes afterwards: the start of the next statement, or
    /// the end of the source.
    pub next: usize,
}

/// The statement to run for a cursor at byte `cursor` of `source`.
///
/// On a blank or comment line this is the next statement below, so stepping
/// does not stall on the gaps between statements.
pub fn step_at(source: &str, cursor: usize) -> Step {
    let cursor = crate::offsets::floor_char_boundary(source, cursor);
    match statement_spans(source) {
        Some(spans) => {
            let line_start = source[..cursor].rfind('\n').map_or(0, |newline| newline + 1);
            // The first statement that has not ended before the cursor's line
            // either contains that line or is the next one below it.
            let index = spans.iter().position(|span| span.end > line_start);
            match index {
                Some(index) => Step {
                    run: spans[index].clone(),
                    next: spans
                        .get(index + 1)
                        .map_or(source.len(), |next| next.start),
                },
                None => Step {
                    run: source.len()..source.len(),
                    next: source.len(),
                },
            }
        }
        // Source that does not parse has no statements to find. Running the
        // current line still reports the error where the reader is looking.
        None => {
            let start = source[..cursor].rfind('\n').map_or(0, |newline| newline + 1);
            let end = source[cursor..]
                .find('\n')
                .map_or(source.len(), |newline| cursor + newline);
            Step {
                run: start..end,
                next: (end + 1).min(source.len()),
            }
        }
    }
}

/// Byte ranges of the top-level statements, or `None` if `source` does not
/// parse.
fn statement_spans(source: &str) -> Option<Vec<Range<usize>>> {
    let tokens = Lexer::new(source).tokenize().ok()?;
    let parsed = Parser::new(tokens).parse().ok()?;
    if parsed.has_errors() {
        return None;
    }
    Some(
        parsed
            .program
            .stmts
            .iter()
            .map(|statement| {
                crate::offsets::char_range_to_bytes(
                    source,
                    statement.span.start,
                    statement.span.end,
                )
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "let a = 1\n\n# a pipeline over three lines\nlet b = [1, 2, 3]\n  |> map(|x| x + a)\n  |> len()\n\nprintln(b)\n";

    fn text(step: &Step) -> &str {
        SCRIPT[step.run.clone()].trim_end()
    }

    #[test]
    fn runs_the_statement_under_the_cursor() {
        let step = step_at(SCRIPT, 3);
        assert_eq!(text(&step), "let a = 1");
        // The cursor moves to the next statement, past the blank and comment lines.
        assert!(SCRIPT[step.next..].starts_with("let b"));
    }

    #[test]
    fn a_multi_line_pipeline_is_one_step_from_any_of_its_lines() {
        let middle = SCRIPT.find("|> map").unwrap() + 4;
        let last = SCRIPT.find("|> len").unwrap();
        for cursor in [SCRIPT.find("let b").unwrap(), middle, last] {
            let step = step_at(SCRIPT, cursor);
            assert_eq!(
                text(&step),
                "let b = [1, 2, 3]\n  |> map(|x| x + a)\n  |> len()"
            );
            assert!(SCRIPT[step.next..].starts_with("println"));
        }
    }

    #[test]
    fn a_blank_or_comment_line_runs_the_next_statement() {
        let comment = SCRIPT.find("# a pipeline").unwrap() + 2;
        assert!(text(&step_at(SCRIPT, comment)).starts_with("let b"));
        let blank = SCRIPT.find("\n\n").unwrap() + 1;
        assert!(text(&step_at(SCRIPT, blank)).starts_with("let b"));
    }

    #[test]
    fn the_last_statement_leaves_the_cursor_at_the_end() {
        let step = step_at(SCRIPT, SCRIPT.find("println").unwrap());
        assert_eq!(text(&step), "println(b)");
        assert_eq!(step.next, SCRIPT.len());

        // Past the last statement there is nothing to run.
        let step = step_at(SCRIPT, SCRIPT.len());
        assert!(step.run.is_empty());
    }

    #[test]
    fn unparseable_source_falls_back_to_the_current_line() {
        let source = "let a = 1\nlet b = (\nlet c = 3\n";
        let step = step_at(source, source.find("let b").unwrap() + 2);
        assert_eq!(&source[step.run.clone()], "let b = (");
        assert!(source[step.next..].starts_with("let c"));
    }

    #[test]
    fn stepping_works_after_non_ascii_comments() {
        let source = "# ─── 濃度 ───\n# ─── 解析 ───\nlet a = 1\nlet b = 2\n";
        let step = step_at(source, source.find("let a").unwrap() + 2);
        assert_eq!(&source[step.run.clone()], "let a = 1");
        assert!(source[step.next..].starts_with("let b"));
    }
}
