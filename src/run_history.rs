//! Run history and provenance log for a Studio session.
//!
//! Records every script run, stepped statement, notebook cell, and REPL
//! command along with its outcome, duration, warning count, and emitted result
//! count so analysts can inspect, replay, copy, or export their session as a
//! reproducible `.bl` script.

use std::path::PathBuf;
use std::time::Duration;

const MAX_RECORDS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    Script,
    Step,
    Cell,
    Repl,
    Action,
}

impl RunKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Script => "Script",
            Self::Step => "Step",
            Self::Cell => "Cell",
            Self::Repl => "REPL",
            Self::Action => "Action",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Ok,
    Error(String),
    Stopped,
}

#[derive(Debug, Clone)]
pub struct RunRecord {
    pub id: usize,
    pub kind: RunKind,
    pub label: String,
    pub preview: String,
    pub source: String,
    pub file: Option<PathBuf>,
    pub echo_value: bool,
    pub line_offset: usize,
    pub elapsed: Option<String>,
    pub warnings: usize,
    pub results: usize,
    pub status: RunStatus,
}

#[derive(Debug, Default)]
pub struct RunHistory {
    next_id: usize,
    records: Vec<RunRecord>,
}

impl RunHistory {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            records: Vec::new(),
        }
    }

    pub fn begin(
        &mut self,
        kind: RunKind,
        label: String,
        source: String,
        file: Option<PathBuf>,
        echo_value: bool,
        line_offset: usize,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let preview = first_meaningful_line(&source);
        self.records.push(RunRecord {
            id,
            kind,
            label,
            preview,
            source,
            file,
            echo_value,
            line_offset,
            elapsed: None,
            warnings: 0,
            results: 0,
            status: RunStatus::Running,
        });
        if self.records.len() > MAX_RECORDS {
            let excess = self.records.len() - MAX_RECORDS;
            self.records.drain(..excess);
        }
        id
    }

    pub fn note_warning(&mut self) {
        if let Some(last) = self
            .records
            .last_mut()
            .filter(|r| r.status == RunStatus::Running)
        {
            last.warnings += 1;
        }
    }

    pub fn note_result(&mut self) {
        if let Some(last) = self
            .records
            .last_mut()
            .filter(|r| r.status == RunStatus::Running)
        {
            last.results += 1;
        }
    }

    pub fn finish(&mut self, elapsed: Duration, error: Option<&str>, stopped: bool) {
        let Some(last) = self
            .records
            .last_mut()
            .filter(|r| r.status == RunStatus::Running)
        else {
            return;
        };
        last.elapsed = Some(format_duration(elapsed));
        last.status = match error {
            Some(msg) => RunStatus::Error(first_line(msg)),
            None if stopped => RunStatus::Stopped,
            None => RunStatus::Ok,
        };
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Entries in reverse chronological order (newest first).
    pub fn newest_first(&self) -> impl Iterator<Item = &RunRecord> {
        self.records.iter().rev()
    }

    /// Export all successful runs in chronological order as a clean `.bl` script.
    pub fn export_script(&self) -> String {
        let mut out = String::from("# BioLang Studio session log\n");
        for rec in &self.records {
            if rec.status != RunStatus::Ok {
                continue;
            }
            out.push_str(&format!("\n# --- #{} [{}] {} ---\n", rec.id, rec.kind.badge(), rec.label));
            out.push_str(rec.source.trim_end());
            out.push('\n');
        }
        out
    }
}

fn first_meaningful_line(source: &str) -> String {
    let line = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .or_else(|| source.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or("");
    if line.chars().count() > 72 {
        let mut s: String = line.chars().take(71).collect();
        s.push('…');
        s
    } else {
        line.to_string()
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).trim().to_string()
}

pub fn format_duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs_f64();
    if seconds < 1.0 {
        format!("{:.0} ms", seconds * 1000.0)
    } else {
        format!("{seconds:.2} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_lifecycle_counts_and_exports_successful_runs_only() {
        let mut hist = RunHistory::new();
        hist.begin(
            RunKind::Script,
            "analysis.bl".into(),
            "# comment\nlet x = 1\n".into(),
            None,
            false,
            0,
        );
        hist.note_warning();
        hist.note_result();
        hist.finish(Duration::from_millis(42), None, false);

        hist.begin(
            RunKind::Repl,
            "broken".into(),
            "undefined_var".into(),
            None,
            true,
            0,
        );
        hist.finish(Duration::from_millis(5), Some("NameError: undefined_var\nline 1"), false);

        assert_eq!(hist.len(), 2);
        let items: Vec<&RunRecord> = hist.newest_first().collect();
        assert_eq!(items[0].id, 2);
        assert_eq!(items[0].status, RunStatus::Error("NameError: undefined_var".into()));
        assert_eq!(items[1].id, 1);
        assert_eq!(items[1].preview, "let x = 1");
        assert_eq!(items[1].warnings, 1);
        assert_eq!(items[1].results, 1);
        assert_eq!(items[1].elapsed.as_deref(), Some("42 ms"));

        let exported = hist.export_script();
        assert!(exported.contains("let x = 1"));
        assert!(!exported.contains("undefined_var"));
    }
}
