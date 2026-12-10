//! Shared character-offset ↔ byte-offset ↔ UTF-16 `Position` conversion.
//!
//! `bl-lexer`, `bl-parser`, `bl-language`, and `bl-runtime::pipe_trace` store
//! `Span` values as **character indices** (indices into `Vec<char>`), whereas
//! Rust `&str` slicing uses **UTF-8 byte offsets** and LSP/GPUI `Position`
//! columns use **UTF-16 code units**. Always convert through this module so
//! non-ASCII comments, identifiers, and strings never panic or drift.

use std::ops::Range;

use gpui_kit::component::input::Position;

/// Convert a 0-based character offset (as produced by `bl-lexer`/`bl-parser`
/// `Span`s) into a valid UTF-8 byte offset in `source`.
pub fn char_to_byte(source: &str, char_offset: usize) -> usize {
    if char_offset == 0 {
        return 0;
    }
    source
        .char_indices()
        .nth(char_offset)
        .map_or(source.len(), |(byte_idx, _)| byte_idx)
}

/// Convert a half-open character range `start..end` into a valid UTF-8 byte
/// range in `source`, ensuring `byte_start <= byte_end <= source.len()`.
pub fn char_range_to_bytes(source: &str, start: usize, end: usize) -> Range<usize> {
    let byte_start = char_to_byte(source, start);
    let byte_end = char_to_byte(source, end.max(start));
    byte_start..byte_end.max(byte_start)
}

/// Clamp `byte_offset` down to the nearest valid UTF-8 character boundary in
/// `source` (`<= source.len()`), guaranteeing `&source[..idx]` cannot panic.
pub fn floor_char_boundary(source: &str, byte_offset: usize) -> usize {
    let mut idx = byte_offset.min(source.len());
    while idx > 0 && !source.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Convert a UTF-8 **byte** offset in `source` into an LSP/GPUI `Position`
/// (0-based line, UTF-16 code unit column). Safe even if `byte_offset` falls
/// mid-character or past EOF.
pub fn position_of_byte(source: &str, byte_offset: usize) -> Position {
    let safe = floor_char_boundary(source, byte_offset);
    let before = &source[..safe];
    let line = before.bytes().filter(|&b| b == b'\n').count();
    let tail = before.rsplit_once('\n').map_or(before, |(_, t)| t);
    let column = tail.encode_utf16().count();
    Position::new(line as u32, column as u32)
}

/// Convert a **character** offset (e.g. from `bl_core::span::Span` or
/// `bl_language::LanguageDiagnostic`) into an LSP/GPUI `Position`.
pub fn position_of_char(source: &str, char_offset: usize) -> Position {
    position_of_byte(source, char_to_byte(source, char_offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_char_offsets_safely_after_multibyte_and_emoji_text() {
        let src = "# ─── 濃度 🧬 ───\nlet x = [1, 2";
        // Line 0 has 15 chars (`# ─── 濃度 🧬 ───`) + '\n' = 16 chars before `let`.
        let let_char = src[..src.find("let").unwrap()].chars().count();
        assert_eq!(char_to_byte(src, let_char), src.find("let").unwrap());
        assert_eq!(position_of_char(src, let_char), Position::new(1, 0));

        // Emoji `🧬` is 1 char, 4 UTF-8 bytes, 2 UTF-16 code units.
        let after_emoji_char = src[..src.find('🧬').unwrap()].chars().count() + 1;
        let pos = position_of_char(src, after_emoji_char);
        assert_eq!(pos.line, 0);
        // `# ─── 濃度 ` is 9 BMP chars + 2 UTF-16 units for `🧬` = 11.
        assert_eq!(pos.character, 11);

        // Even a mid-character byte offset never panics.
        let mid_cjk = src.find('濃').unwrap() + 1;
        assert!(!src.is_char_boundary(mid_cjk));
        let floored = position_of_byte(src, mid_cjk);
        assert_eq!(floored.line, 0);

        // Diagnostics on non-ASCII source convert cleanly without panicking.
        let diags = bl_language::diagnose(src);
        assert!(!diags.is_empty());
        for d in diags {
            let start = position_of_char(src, d.start);
            let end = position_of_char(src, d.end);
            assert!(start.line <= end.line);
            assert_eq!(start.line, 1);
        }
    }
}
