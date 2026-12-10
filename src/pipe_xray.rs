//! Pipe X-Ray: turn `bl_runtime::pipe_trace::PipeStage` data into view rows
//! showing row flow (`in -> out`), retention percentage, timing share, and
//! where a pipeline first emptied or failed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bl_runtime::pipe_trace::{PipeSize, PipeStage};

use crate::session::group_thousands;

/// Maximum characters of a stage expression shown on one line.
const MAX_STAGE_CHARS: usize = 56;

/// One `|>` stage ready for the Pipe X-Ray panel.
#[derive(Debug, Clone, PartialEq)]
pub struct StageView {
    /// 1-based line number in the file where the stage is written.
    pub line: usize,
    /// File containing the stage, when known (either the run's file or an import).
    pub file: Option<PathBuf>,
    /// Short location label, e.g. `"L14"` or `"helpers.bl:22"`.
    pub place: String,
    /// Single-line snippet of the right-hand side of `|>`.
    pub stage: String,
    /// Number of times the stage ran.
    pub calls: u64,
    /// Formatted input count (`"12,480"`, `"stream"`, `"-"`).
    pub rows_in: String,
    /// Formatted output count (`"312"`, `"stream"`, `"-"`, or `"failed"`).
    pub rows_out: String,
    /// Percentage of rows retained (`out / in * 100`) when both are counts and `in > 0`.
    pub retention_pct: Option<f64>,
    /// Formatted wall time (`"0.12 ms"`, `"18 ms"`, `"1.42 s"`).
    pub elapsed_text: String,
    /// Elapsed time in milliseconds.
    pub elapsed_ms: f64,
    /// Share of total traced pipe time in `0.0..=1.0`, for the timing bar.
    pub time_share: f32,
    /// True for the first stage that received rows (> 0) and emitted 0 rows.
    pub emptied: bool,
    /// True when at least one execution of this stage failed.
    pub failed: bool,
    /// Number of failed executions.
    pub failures: u64,
}

impl StageView {
    /// Compact flow summary, e.g. `"1,000 → 42 (4.2%)"` or `"1,000 → failed"`.
    pub fn flow_label(&self) -> String {
        if self.failed && self.rows_out == "failed" {
            format!("{} → failed", self.rows_in)
        } else if let Some(pct) = self.retention_pct {
            format!("{} → {} ({})", self.rows_in, self.rows_out, format_pct(pct))
        } else {
            format!("{} → {}", self.rows_in, self.rows_out)
        }
    }
}

/// Convert raw runtime `PipeStage` records into UI-ready `StageView` items.
///
/// `line_offset` is the 0-based starting line of `main_source` inside its
/// document (non-zero when running a selection or single statement via
/// Ctrl+Enter), so reported line numbers match the editor.
pub fn build(
    stages: &[PipeStage],
    main_file: Option<&Path>,
    main_source: &str,
    line_offset: usize,
) -> Vec<StageView> {
    if stages.is_empty() {
        return Vec::new();
    }

    let main_canon = main_file.map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    let main_lines = LineIndex::new(main_source);
    let mut imported_sources: HashMap<PathBuf, (String, LineIndex)> = HashMap::new();

    let total_ms: f64 = stages.iter().map(|s| s.elapsed.as_secs_f64() * 1000.0).sum();

    // First stage that received rows and passed none on — where an empty
    // result originated.
    let first_emptied = stages.iter().position(|s| {
        matches!(s.rows_in, PipeSize::Count(n) if n > 0)
            && s.rows_out == Some(PipeSize::Count(0))
            && s.failures == 0
    });

    stages
        .iter()
        .enumerate()
        .map(|(index, stage)| {
            let (line, file, place, snippet) = match (&stage.file, &main_canon) {
                (Some(path), Some(main)) if path != main => {
                    let (src, lines) = imported_sources.entry(path.clone()).or_insert_with(|| {
                        let src = std::fs::read_to_string(path).unwrap_or_default();
                        let lines = LineIndex::new(&src);
                        (src, lines)
                    });
                    let line = lines.line_of(stage.span.start);
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    (
                        line,
                        Some(path.clone()),
                        format!("{name}:{line}"),
                        extract_snippet(src, stage.span.start, stage.span.end),
                    )
                }
                (Some(path), None) => {
                    let (src, lines) = imported_sources.entry(path.clone()).or_insert_with(|| {
                        let src = std::fs::read_to_string(path).unwrap_or_default();
                        let lines = LineIndex::new(&src);
                        (src, lines)
                    });
                    let line = lines.line_of(stage.span.start);
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    (
                        line,
                        Some(path.clone()),
                        format!("{name}:{line}"),
                        extract_snippet(src, stage.span.start, stage.span.end),
                    )
                }
                _ => {
                    let line = main_lines.line_of(stage.span.start) + line_offset;
                    (
                        line,
                        main_file.map(Path::to_path_buf),
                        format!("L{line}"),
                        extract_snippet(main_source, stage.span.start, stage.span.end),
                    )
                }
            };

            let rows_in = format_size(stage.rows_in);
            let rows_out = match stage.rows_out {
                Some(out) => format_size(out),
                None => "failed".to_string(),
            };
            let retention_pct = match (stage.rows_in, stage.rows_out) {
                (PipeSize::Count(input), Some(PipeSize::Count(output))) if input > 0 => {
                    Some((output as f64 / input as f64) * 100.0)
                }
                _ => None,
            };

            let elapsed_ms = stage.elapsed.as_secs_f64() * 1000.0;
            let time_share = if total_ms > 0.0 {
                (elapsed_ms / total_ms).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };

            StageView {
                line,
                file,
                place,
                stage: snippet,
                calls: stage.calls,
                rows_in,
                rows_out,
                retention_pct,
                elapsed_text: format_duration(stage.elapsed.as_secs_f64()),
                elapsed_ms,
                time_share,
                emptied: Some(index) == first_emptied,
                failed: stage.failures > 0,
                failures: stage.failures,
            }
        })
        .collect()
}

/// One-line summary shown at the top of the Pipe X-Ray panel.
pub fn summary(stages: &[StageView]) -> String {
    if stages.is_empty() {
        return "No |> stages ran.".to_string();
    }
    let noun = if stages.len() == 1 { "stage" } else { "stages" };
    let total_seconds: f64 = stages.iter().map(|s| s.elapsed_ms / 1000.0).sum();
    let mut text = format!("{} {noun} · {}", stages.len(), format_duration(total_seconds));
    if let Some(failed) = stages.iter().find(|s| s.failed) {
        text.push_str(&format!(" · failed at {}", failed.place));
    } else if let Some(emptied) = stages.iter().find(|s| s.emptied) {
        text.push_str(&format!(" · emptied at {}", emptied.place));
    }
    text
}

fn format_size(size: PipeSize) -> String {
    match size {
        PipeSize::Count(n) => group_thousands(n as usize),
        PipeSize::Stream => "stream".to_string(),
        PipeSize::Other => "-".to_string(),
    }
}

fn format_pct(pct: f64) -> String {
    if (pct - pct.round()).abs() < 0.05 {
        format!("{:.0}%", pct.round())
    } else {
        format!("{pct:.1}%")
    }
}

fn format_duration(seconds: f64) -> String {
    if seconds >= 1.0 {
        format!("{seconds:.2} s")
    } else if seconds >= 0.001 {
        format!("{:.0} ms", seconds * 1000.0)
    } else {
        format!("{:.2} ms", seconds * 1000.0)
    }
}

fn extract_snippet(source: &str, start: usize, end: usize) -> String {
    let range = crate::offsets::char_range_to_bytes(source, start, end);
    let text = source.get(range).unwrap_or("");
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > MAX_STAGE_CHARS {
        let cut: String = flat.chars().take(MAX_STAGE_CHARS - 1).collect();
        format!("{cut}…")
    } else {
        flat
    }
}

/// Fast character-offset -> 1-based line number lookup (matches `bl-lexer`
/// `Span` character indices even when earlier lines contain multi-byte UTF-8).
struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        for (char_index, ch) in source.chars().enumerate() {
            if ch == '\n' {
                line_starts.push(char_index + 1);
            }
        }
        Self { line_starts }
    }

    fn line_of(&self, char_offset: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start <= char_offset)
            .max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bl_core::span::Span;
    use std::time::Duration;

    fn make_stage(
        span: Span,
        rows_in: PipeSize,
        rows_out: Option<PipeSize>,
        millis: u64,
        failures: u64,
    ) -> PipeStage {
        PipeStage {
            span,
            file: None,
            calls: 1,
            rows_in,
            rows_out,
            elapsed: Duration::from_millis(millis),
            failures,
        }
    }

    #[test]
    fn builds_flow_retention_time_share_and_flags_first_emptied_stage() {
        let source = "data\n  |> filter(|r| r.score > 10)\n  |> filter(|r| r.score > 999)\n  |> sort_by(\"score\")\n";
        let s1_start = source.find("filter(|r| r.score > 10)").unwrap();
        let s1_end = s1_start + "filter(|r| r.score > 10)".len();
        let s2_start = source.find("filter(|r| r.score > 999)").unwrap();
        let s2_end = s2_start + "filter(|r| r.score > 999)".len();
        let s3_start = source.find("sort_by(\"score\")").unwrap();
        let s3_end = s3_start + "sort_by(\"score\")".len();

        let stages = vec![
            make_stage(
                Span::new(s1_start, s1_end),
                PipeSize::Count(1000),
                Some(PipeSize::Count(250)),
                30,
                0,
            ),
            make_stage(
                Span::new(s2_start, s2_end),
                PipeSize::Count(250),
                Some(PipeSize::Count(0)),
                60,
                0,
            ),
            make_stage(
                Span::new(s3_start, s3_end),
                PipeSize::Count(0),
                Some(PipeSize::Count(0)),
                10,
                0,
            ),
        ];

        let views = build(&stages, None, source, 0);
        assert_eq!(views.len(), 3);

        assert_eq!(views[0].line, 2);
        assert_eq!(views[0].place, "L2");
        assert_eq!(views[0].stage, "filter(|r| r.score > 10)");
        assert_eq!(views[0].flow_label(), "1,000 → 250 (25%)");
        assert!((views[0].time_share - 0.3).abs() < 1e-5);
        assert!(!views[0].emptied);

        // Second stage is the first one that turned non-empty input into 0 rows.
        assert_eq!(views[1].line, 3);
        assert_eq!(views[1].flow_label(), "250 → 0 (0%)");
        assert!(views[1].emptied);
        assert!((views[1].time_share - 0.6).abs() < 1e-5);

        // Third stage only inherited 0 rows, so it is not blamed as emptied.
        assert!(!views[2].emptied);
        assert_eq!(views[2].retention_pct, None);

        assert!(summary(&views).contains("emptied at L3"));
    }

    #[test]
    fn line_offset_shifts_stage_lines_for_selection_runs() {
        let snippet = "x\n  |> map(|n| n + 1)\n";
        let start = snippet.find("map").unwrap();
        let end = snippet.len() - 1;
        let stages = vec![make_stage(
            Span::new(start, end),
            PipeSize::Count(4),
            Some(PipeSize::Count(4)),
            5,
            0,
        )];
        let views = build(&stages, None, snippet, 10);
        assert_eq!(views[0].line, 12);
        assert_eq!(views[0].place, "L12");
    }

    #[test]
    fn failed_stage_shows_failed_flow_and_summary() {
        let source = "x |> bad_stage()";
        let start = source.find("bad_stage").unwrap();
        let stages = vec![make_stage(
            Span::new(start, source.len()),
            PipeSize::Count(50),
            None,
            2,
            1,
        )];
        let views = build(&stages, None, source, 0);
        assert!(views[0].failed);
        assert_eq!(views[0].flow_label(), "50 → failed");
        assert!(summary(&views).contains("failed at L1"));
    }

    #[test]
    fn non_ascii_comments_keep_exact_stage_line_and_snippet() {
        let source = "# ─── 濃度 ───\n# ─── 解析 ───\n\nlet nums = [1, 2, 3]\nnums |> map(|n| n + 1)\n";
        let stage_byte_start = source.find("map(|n| n + 1)").unwrap();
        let stage_char_start = source[..stage_byte_start].chars().count();
        let stage_char_end = stage_char_start + "map(|n| n + 1)".chars().count();
        let stages = vec![make_stage(
            Span::new(stage_char_start, stage_char_end),
            PipeSize::Count(3),
            Some(PipeSize::Count(3)),
            1,
            0,
        )];

        let views = build(&stages, None, source, 0);
        assert_eq!(views[0].line, 5);
        assert_eq!(views[0].place, "L5");
        assert_eq!(views[0].stage, "map(|n| n + 1)");
    }
}
