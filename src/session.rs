//! The BioLang session: one interpreter on one dedicated thread.
//!
//! The interpreter is embedded in-process rather than spawned as `bl`, which is
//! what the Tauri workbench does. That is the point of the native studio: the
//! session keeps its variables between runs, so the inspector can show them
//! and the REPL can continue from a script's state without serialising
//! anything across a process boundary.
//!
//! A thread cannot be killed from outside, so stopping a run is cooperative:
//! [`Session::stop`] sets a flag the interpreter checks at every statement and
//! call. A single builtin that runs for a long time on its own finishes before
//! the stop is seen.
//!
//! `Value` never leaves this thread. Everything the UI needs is converted to
//! plain view data here, so nothing in the UI depends on whether the runtime's
//! values are `Send`.

use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bl_core::value::{Table, Value};
use bl_lexer::Lexer;
use bl_parser::Parser;
use bl_runtime::Interpreter;
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

/// Rows of a displayed table that are converted for the grid. The grid is
/// virtualised, so this bounds conversion time and memory, not rendering.
const MAX_TABLE_ROWS: usize = 100_000;
/// Results kept per run. A loop that prints a table per iteration should not
/// be able to exhaust memory through the results panel.
const MAX_RESULTS_PER_RUN: usize = 50;
/// The interpreter recurses on the native stack; the CLI runs it with the same
/// allowance.
const STACK_BYTES: usize = 256 * 1024 * 1024;

pub enum Command {
    Run {
        source: String,
        /// The file the source came from, for relative imports and error
        /// locations. `None` for REPL input and unsaved buffers.
        file: Option<PathBuf>,
        /// REPL input echoes its value like a REPL; a script run does not,
        /// unless the value is a table or a plot.
        echo_value: bool,
        /// Collect per-stage `|>` counts and timings for Pipe X-Ray.
        trace: bool,
        /// 0-based line offset of `source` inside its document (non-zero when
        /// running a selection or statement with Ctrl+Enter).
        line_offset: usize,
    },
    /// Reset the interpreter to a clean state, clearing all user variables.
    Reset,
}

pub enum Event {
    Started,
    Output(String),
    Warning(String),
    Result(ResultView),
    Finished {
        error: Option<String>,
        /// The run ended because [`Session::stop`] was called.
        stopped: bool,
        elapsed: Duration,
        variables: Vec<Variable>,
        /// Per-stage `|>` trace when `Command::Run { trace: true, .. }`.
        pipe_stages: Vec<crate::pipe_xray::StageView>,
    },
}

#[derive(Clone)]
pub enum ResultView {
    Table(Arc<TableView>),
    Plot(Arc<str>),
}

pub use crate::table::TableView;

#[derive(Clone)]
pub struct Variable {
    pub name: String,
    pub kind: String,
    pub summary: String,
    /// Table column names or Record keys, used for dot-completions and hover docs.
    pub fields: Vec<String>,
}

pub struct Session {
    commands: mpsc::Sender<Command>,
    interrupt: Arc<AtomicBool>,
}

impl Session {
    /// Start a session. Events arrive on the returned receiver in order.
    pub fn start() -> (Self, UnboundedReceiver<Event>) {
        let (command_tx, command_rx) = mpsc::channel::<Command>();
        let (event_tx, event_rx) = unbounded::<Event>();
        let interrupt = Arc::new(AtomicBool::new(false));
        let worker_interrupt = interrupt.clone();
        std::thread::Builder::new()
            .name("biolang-session".into())
            .stack_size(STACK_BYTES)
            .spawn(move || worker(command_rx, event_tx, worker_interrupt))
            .expect("failed to start the BioLang session thread");
        (
            Self {
                commands: command_tx,
                interrupt,
            },
            event_rx,
        )
    }

    pub fn send(&self, command: Command) {
        // A send only fails if the worker died, and the worker reports its own
        // failures before it goes.
        let _ = self.commands.send(command);
    }

    /// Ask the running program to stop. Does nothing useful when idle: the
    /// worker clears the request before each run.
    pub fn stop(&self) {
        self.interrupt.store(true, Ordering::Relaxed);
    }
}

fn worker(
    commands: mpsc::Receiver<Command>,
    events: UnboundedSender<Event>,
    interrupt: Arc<AtomicBool>,
) {
    bl_runtime::interrupt::set_interrupt_flag(Some(interrupt.clone()));
    let mut interpreter = Interpreter::new();
    // Everything defined before the first run is a builtin; the inspector
    // shows what the user defined.
    let mut builtins: HashSet<String> = interpreter
        .env()
        .list_global_vars()
        .into_iter()
        .map(|(name, _)| name.to_string())
        .collect();

    let output = events.clone();
    bl_runtime::builtins::set_output_sink(Some(Arc::new(move |text: &str| {
        let _ = output.unbounded_send(Event::Output(strip_ansi(text)));
    })));

    let warnings = events.clone();
    bl_core::warnings::set_sink(Some(Arc::new(move |message: &str| {
        let _ = warnings.unbounded_send(Event::Warning(strip_ansi(message)));
    })));

    while let Ok(command) = commands.recv() {
        let Command::Run {
            source,
            file,
            echo_value,
            trace,
            line_offset,
        } = command
        else {
            interrupt.store(false, Ordering::Relaxed);
            bl_core::warnings::reset();
            interpreter = Interpreter::new();
            builtins = interpreter
                .env()
                .list_global_vars()
                .into_iter()
                .map(|(name, _)| name.to_string())
                .collect();
            let _ = events.unbounded_send(Event::Finished {
                error: None,
                stopped: false,
                elapsed: Duration::ZERO,
                variables: Vec::new(),
                pipe_stages: Vec::new(),
            });
            continue;
        };
        // A stop pressed after the last run ended must not cancel this one,
        // and warnings raised in an earlier run should be shown again if a
        // later run hits the same condition.
        interrupt.store(false, Ordering::Relaxed);
        bl_core::warnings::reset();
        let _ = events.unbounded_send(Event::Started);
        let started = Instant::now();

        let shown = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        {
            let events = events.clone();
            let shown = shown.clone();
            bl_runtime::builtins::set_display_sink(Some(Arc::new(move |value: &Value, _| {
                if let Some(view) = result_view(value) {
                    if shown.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                        < MAX_RESULTS_PER_RUN
                    {
                        let _ = events.unbounded_send(Event::Result(view));
                    }
                }
            })));
        }

        let run_file = file.clone();
        interpreter.set_current_file(file);
        interpreter.pipe_trace = trace.then(Vec::new);
        let outcome = catch_unwind(AssertUnwindSafe(|| run(&mut interpreter, &source)));
        bl_runtime::builtins::set_display_sink(None);

        let mut stopped = false;
        let mut pipe_stages = Vec::new();
        let error = match outcome {
            Ok(Ok(value)) => {
                if let Some(stages) = interpreter.pipe_trace.take() {
                    pipe_stages =
                        crate::pipe_xray::build(&stages, run_file.as_deref(), &source, line_offset);
                }
                if let Some(view) = result_view(&value) {
                    let _ = events.unbounded_send(Event::Result(view));
                } else if echo_value && !matches!(value, Value::Nil) {
                    let _ = events.unbounded_send(Event::Output(format!("{value}\n")));
                }
                if !matches!(value, Value::Nil) {
                    interpreter.env_mut().define("_".to_string(), value);
                }
                None
            }
            Ok(Err(failure)) if failure.interrupted => {
                if let Some(stages) = interpreter.pipe_trace.take() {
                    pipe_stages =
                        crate::pipe_xray::build(&stages, run_file.as_deref(), &source, line_offset);
                }
                stopped = true;
                None
            }
            Ok(Err(failure)) => {
                if let Some(stages) = interpreter.pipe_trace.take() {
                    pipe_stages =
                        crate::pipe_xray::build(&stages, run_file.as_deref(), &source, line_offset);
                }
                Some(failure.message)
            }
            Err(_) => {
                // A panic may have left the interpreter half-updated. Starting
                // clean loses the session's variables, which is better than
                // continuing from a state nothing can vouch for.
                interpreter = Interpreter::new();
                builtins = interpreter
                    .env()
                    .list_global_vars()
                    .into_iter()
                    .map(|(name, _)| name.to_string())
                    .collect();
                Some("The interpreter crashed while running this code. The session was reset, so its variables are gone.".to_string())
            }
        };

        let _ = events.unbounded_send(Event::Finished {
            error,
            stopped,
            elapsed: started.elapsed(),
            variables: variables(&interpreter, &builtins),
            pipe_stages,
        });
    }
}

/// The syntax error in `source`, if it does not parse.
pub fn syntax_error(source: &str) -> Option<String> {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(tokens) => tokens,
        Err(error) => return Some(error.format_with_source(source)),
    };
    match Parser::new(tokens).parse() {
        Ok(parsed) => parsed
            .errors
            .first()
            .map(|error| error.format_with_source(source)),
        Err(error) => Some(error.format_with_source(source)),
    }
}

struct Failure {
    message: String,
    /// The run was stopped by the host rather than failing by itself.
    interrupted: bool,
}

fn run(interpreter: &mut Interpreter, source: &str) -> Result<Value, Failure> {
    let failed = |error: &bl_core::error::BioLangError| Failure {
        message: error.format_with_source(source),
        interrupted: error.kind == bl_core::error::ErrorKind::Interrupted,
    };
    let tokens = Lexer::new(source).tokenize().map_err(|error| failed(&error))?;
    let parsed = Parser::new(tokens).parse().map_err(|error| failed(&error))?;
    if parsed.has_errors() {
        return Err(Failure {
            message: parsed
                .errors
                .iter()
                .map(|error| error.format_with_source(source))
                .collect::<Vec<_>>()
                .join("\n\n"),
            interrupted: false,
        });
    }
    interpreter
        .run(&parsed.program)
        .map_err(|error| failed(&error))
}

/// The typed view of a value worth showing outside the console: a table, or an
/// SVG document, which is what every plotting builtin returns.
fn result_view(value: &Value) -> Option<ResultView> {
    match value {
        Value::Table(table) => Some(ResultView::Table(Arc::new(table_view(table)))),
        Value::Str(text) if looks_like_svg(text) => Some(ResultView::Plot(Arc::from(text.as_str()))),
        _ => None,
    }
}

fn looks_like_svg(text: &str) -> bool {
    let head = text.trim_start();
    (head.starts_with("<svg") || head.starts_with("<?xml")) && text.contains("</svg>")
}

fn table_view(table: &Table) -> TableView {
    TableView {
        columns: table.columns.clone(),
        types: table.column_types(),
        rows: table
            .rows
            .iter()
            .take(MAX_TABLE_ROWS)
            .map(|row| row.iter().map(cell_text).collect())
            .collect(),
        total_rows: table.rows.len(),
    }
}

fn cell_text(value: &Value) -> String {
    match value {
        Value::Nil => String::new(),
        Value::Str(text) => text.clone(),
        other => one_line(&other.to_string(), 200),
    }
}

fn variables(interpreter: &Interpreter, builtins: &HashSet<String>) -> Vec<Variable> {
    let mut variables: Vec<Variable> = interpreter
        .env()
        .list_global_vars()
        .into_iter()
        .filter(|(name, value)| {
            *name != "_"
                && !builtins.contains(*name)
                && !matches!(value, Value::NativeFunction { .. })
        })
        .map(|(name, value)| Variable {
            name: name.to_string(),
            kind: value.type_of().to_string(),
            summary: summarize(value),
            fields: extract_fields(value),
        })
        .collect();
    variables.sort_by(|left, right| left.name.cmp(&right.name));
    variables
}

fn extract_fields(value: &Value) -> Vec<String> {
    match value {
        Value::Table(table) => table.columns.iter().take(128).cloned().collect(),
        Value::Record(map) => {
            let mut keys: Vec<String> = map.keys().take(128).cloned().collect();
            keys.sort();
            keys
        }
        _ => Vec::new(),
    }
}

fn summarize(value: &Value) -> String {
    match value {
        Value::Table(table) => format!(
            "{} rows × {} cols",
            group_thousands(table.rows.len()),
            table.columns.len()
        ),
        Value::List(items) => format!("{} items", group_thousands(items.len())),
        Value::Map(entries) | Value::Record(entries) => format!("{} fields", entries.len()),
        Value::Matrix(matrix) => format!("{} × {}", matrix.nrow, matrix.ncol),
        Value::DNA(seq) => format!(
            "{} bp · GC {:.1}%",
            group_thousands(seq.data.len()),
            bl_core::bio_core::seq_ops::gc_content(&seq.data) * 100.0
        ),
        Value::RNA(seq) => format!(
            "{} nt · GC {:.1}%",
            group_thousands(seq.data.len()),
            bl_core::bio_core::seq_ops::gc_content(&seq.data) * 100.0
        ),
        Value::Protein(seq) => format!("{} aa", group_thousands(seq.data.len())),
        Value::Function { .. } => "function".to_string(),
        other => one_line(&other.to_string(), 80),
    }
}

fn one_line(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (count, character) in text.chars().enumerate() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        out.push(if character == '\n' || character == '\r' {
            ' '
        } else {
            character
        });
    }
    out
}

pub fn group_thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Remove ANSI escape sequences. Some builtins colour their terminal output;
/// the console is plain text.
fn strip_ansi(text: &str) -> String {
    if !text.contains('\u{1b}') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '\u{1b}' {
            out.push(character);
            continue;
        }
        if characters.peek() == Some(&'[') {
            characters.next();
            // CSI: parameters, then one final byte in '@'..='~'.
            for next in characters.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_colour_codes_and_keeps_text() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m plain"), "red plain");
        assert_eq!(strip_ansi("no codes"), "no codes");
    }

    #[test]
    fn groups_thousands() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1_420_810), "1,420,810");
    }

    #[test]
    fn recognises_svg_documents_only() {
        assert!(looks_like_svg("<svg xmlns=\"x\"></svg>"));
        assert!(looks_like_svg("<?xml version=\"1.0\"?>\n<svg></svg>"));
        assert!(!looks_like_svg("<svg is mentioned in prose"));
        assert!(!looks_like_svg("plain text"));
    }

    /// Run `source` in `session` and collect everything it reports.
    fn run_to_end(
        session: &Session,
        events: &mut UnboundedReceiver<Event>,
        source: &str,
        echo_value: bool,
    ) -> (String, Vec<ResultView>, Option<String>, Vec<Variable>) {
        let (output, results, error, _, variables) = finish(events, || {
            session.send(Command::Run {
                source: source.to_string(),
                file: None,
                echo_value,
                trace: true,
                line_offset: 0,
            })
        });
        (output, results, error, variables)
    }

    /// Call `start`, then collect everything reported until the run finishes.
    fn finish(
        events: &mut UnboundedReceiver<Event>,
        start: impl FnOnce(),
    ) -> (String, Vec<ResultView>, Option<String>, bool, Vec<Variable>) {
        use futures::StreamExt as _;
        start();
        let mut output = String::new();
        let mut results = Vec::new();
        futures::executor::block_on(async {
            loop {
                match events.next().await.expect("the session ended early") {
                    Event::Started => {}
                    Event::Output(text) => output.push_str(&text),
                    Event::Warning(_) => {}
                    Event::Result(view) => results.push(view),
                    Event::Finished {
                        error,
                        stopped,
                        variables,
                        ..
                    } => return (output, results, error, stopped, variables),
                }
            }
        })
    }

    #[test]
    fn the_starter_script_runs_and_reports_its_table_and_variables() {
        let (session, mut events) = Session::start();
        let (output, results, error, variables) =
            run_to_end(&session, &mut events, crate::app::STARTER, false);

        assert_eq!(error, None);
        assert!(output.contains("GC content:"), "output was {output:?}");
        let [ResultView::Table(table)] = results.as_slice() else {
            panic!("expected one table result, got {}", results.len());
        };
        // Records do not keep field order, so columns are found by name.
        let gene = table
            .columns
            .iter()
            .position(|column| column == "gene")
            .expect("a gene column");
        assert_eq!(table.columns.len(), 3);
        assert_eq!(table.total_rows, 2);
        let genes: Vec<&str> = table.rows.iter().map(|row| row[gene].as_str()).collect();
        assert_eq!(genes, ["BRCA1", "EGFR"]);
        let names: Vec<&str> = variables.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["genes", "seq"]);
        assert_eq!(variables[0].summary, "3 rows × 3 cols");
    }

    #[test]
    fn load_statements_for_the_sample_files_run() {
        // "Load into session" is only as good as the reader builtins it names.
        let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/examples/sample-data");
        let (session, mut events) = Session::start();
        for name in [
            "annotations.gff",
            "calls.vcf",
            "chip_peaks.bed",
            "contigs.fa",
            "counts.tsv",
            "data.sam",
            "gene_counts.csv",
            "reads.fq",
        ] {
            let path = samples.join(name);
            let format = crate::viewer::Format::of(&path).unwrap();
            let code = crate::viewer::load_statement(&path, format, |_| false);
            let (_, _, error, variables) = run_to_end(&session, &mut events, &code, true);
            assert_eq!(error, None, "{code}");
            let variable = crate::viewer::variable_name(&path);
            assert!(
                variables.iter().any(|known| known.name == variable),
                "{code} did not define {variable}"
            );
        }
    }

    #[test]
    fn stopping_ends_an_endless_run_and_the_session_carries_on() {
        let (session, mut events) = Session::start();
        let (_, _, error, _) = run_to_end(&session, &mut events, "let kept = 7", false);
        assert_eq!(error, None);

        let (_, _, error, stopped, variables) = finish(&mut events, || {
            session.send(Command::Run {
                source: "let n = 0\nwhile true { n = n + 1 }".to_string(),
                file: None,
                echo_value: false,
                trace: false,
                line_offset: 0,
            });
            std::thread::sleep(Duration::from_millis(100));
            session.stop();
        });
        // Stopping is not a failure, and what the session had is still there.
        assert!(stopped);
        assert_eq!(error, None);
        assert!(variables.iter().any(|variable| variable.name == "kept"));

        // The stop request does not leak into the next run.
        let (output, _, error, _) = run_to_end(&session, &mut events, "kept + 1", true);
        assert_eq!(error, None);
        assert_eq!(output.trim(), "8");
    }

    #[test]
    fn the_session_keeps_variables_between_runs_and_reports_errors() {
        let (session, mut events) = Session::start();
        let (_, _, error, _) = run_to_end(&session, &mut events, "let x = 41", false);
        assert_eq!(error, None);

        // The REPL continues from the script's state and echoes its value.
        let (output, _, error, _) = run_to_end(&session, &mut events, "x + 1", true);
        assert_eq!(error, None);
        assert_eq!(output.trim(), "42");

        let (_, _, error, variables) = run_to_end(&session, &mut events, "x +* 2", false);
        assert!(error.is_some());
        // A failed run does not lose the session.
        assert!(variables.iter().any(|variable| variable.name == "x"));
    }

    #[test]
    fn runtime_warnings_reach_the_session_and_reset_between_runs() {
        use futures::StreamExt as _;
        let (session, mut events) = Session::start();
        let source = r#"
            let a = table([{chrom: "chr1", start: 0, end: 100}])
            let b = table([{chrom: "1", start: 50, end: 150}])
            intersect(a, b)
        "#;
        for run_index in 0..2 {
            session.send(Command::Run {
                source: source.to_string(),
                file: None,
                echo_value: false,
                trace: false,
                line_offset: 0,
            });
            let mut warnings = Vec::new();
            futures::executor::block_on(async {
                loop {
                    match events.next().await.expect("the session ended early") {
                        Event::Warning(message) => warnings.push(message),
                        Event::Finished { error, .. } => {
                            assert_eq!(error, None);
                            break;
                        }
                        _ => {}
                    }
                }
            });
            assert!(
                !warnings.is_empty(),
                "run {run_index} should deliver the chromosome-prefix warning"
            );
            assert!(
                warnings[0].contains("chr"),
                "unexpected warning text: {:?}",
                warnings[0]
            );
        }
    }

    #[test]
    fn pipe_xray_captures_row_flow_emptied_and_failed_stages() {
        use futures::StreamExt as _;
        let (session, mut events) = Session::start();

        let run_traced = |source: &str, line_offset: usize, events: &mut UnboundedReceiver<Event>| {
            session.send(Command::Run {
                source: source.to_string(),
                file: None,
                echo_value: false,
                trace: true,
                line_offset,
            });
            futures::executor::block_on(async {
                loop {
                    if let Event::Finished {
                        error, pipe_stages, ..
                    } = events.next().await.expect("the session ended early")
                    {
                        return (error, pipe_stages);
                    }
                }
            })
        };

        // 1. Multi-stage pipeline with row filtering and an emptied stage.
        let source = "\
let rows = table([
  {gene: \"TP53\", len: 100},
  {gene: \"BRCA1\", len: 200},
  {gene: \"EGFR\", len: 300},
])
rows
  |> filter(|r| r.len >= 200)
  |> filter(|r| r.len > 999)
  |> sort_by(\"len\")
";
        let (error, stages) = run_traced(source, 5, &mut events);
        assert_eq!(error, None);
        assert_eq!(stages.len(), 3);
        assert_eq!(stages[0].rows_in, "3");
        assert_eq!(stages[0].rows_out, "2");
        assert_eq!(stages[0].line, 12); // line 7 in source + line_offset 5
        assert!(!stages[0].emptied);

        assert_eq!(stages[1].rows_in, "2");
        assert_eq!(stages[1].rows_out, "0");
        assert!(stages[1].emptied);

        assert_eq!(stages[2].rows_in, "0");
        assert_eq!(stages[2].rows_out, "0");
        assert!(!stages[2].emptied);

        // 2. Failing stage is still captured in the trace.
        let failing = "[1, 2, 3]\n  |> map(|n| n * 2)\n  |> filter(|n| n / 0 > 1)\n";
        let (error, stages) = run_traced(failing, 0, &mut events);
        assert!(error.is_some());
        assert_eq!(stages.len(), 2);
        assert!(!stages[0].failed);
        assert!(stages[1].failed);
        assert_eq!(stages[1].rows_out, "failed");

        // 3. Non-ASCII comments above a pipeline still report exact line & stage text.
        let unicode = "# ─── 濃度 ───\n# ─── 解析 ───\n\nlet nums = [1, 2, 3]\nnums |> map(|n| n + 1)\n";
        let (error, stages) = run_traced(unicode, 0, &mut events);
        assert_eq!(error, None);
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].line, 5);
        assert_eq!(stages[0].stage, "map(|n| n + 1)");
    }

    #[test]
    fn restarting_the_session_clears_user_variables_and_keeps_working() {
        let (session, mut events) = Session::start();
        let (_, _, error, vars) = run_to_end(&session, &mut events, "let temp = 99", false);
        assert_eq!(error, None);
        assert!(vars.iter().any(|v| v.name == "temp"));

        let (_, _, error, _, vars) = finish(&mut events, || session.send(Command::Reset));
        assert_eq!(error, None);
        assert!(vars.is_empty());

        let (output, _, error, _) = run_to_end(&session, &mut events, "1 + 2", true);
        assert_eq!(error, None);
        assert_eq!(output.trim(), "3");
    }
}
