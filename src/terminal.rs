//! Lightweight interactive command terminal backed by the system shell.
//!
//! Runs commands on a dedicated background thread, streams stdout/stderr back
//! to the UI as lines arrive, tracks working directory across `cd` commands,
//! and supports killing a running child process immediately.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

pub enum TermCommand {
    Run { command: String, cwd: PathBuf },
}

pub enum TermEvent {
    Started { command: String },
    Stdout(String),
    Stderr(String),
    CwdChanged(PathBuf),
    Finished {
        exit_code: Option<i32>,
        killed: bool,
        elapsed: Duration,
    },
}

pub struct Terminal {
    commands: mpsc::Sender<TermCommand>,
    active_child: Arc<Mutex<Option<Child>>>,
}

impl Terminal {
    pub fn start() -> (Self, UnboundedReceiver<TermEvent>) {
        let (cmd_tx, cmd_rx) = mpsc::channel::<TermCommand>();
        let (evt_tx, evt_rx) = unbounded::<TermEvent>();
        let active_child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let worker_child = active_child.clone();

        std::thread::Builder::new()
            .name("biolang-terminal".into())
            .spawn(move || worker(cmd_rx, evt_tx, worker_child))
            .expect("failed to start BioLang Studio terminal thread");

        (
            Self {
                commands: cmd_tx,
                active_child,
            },
            evt_rx,
        )
    }

    pub fn run(&self, command: String, cwd: PathBuf) {
        let _ = self.commands.send(TermCommand::Run { command, cwd });
    }

    /// Kill the currently running command and its child process tree, if any.
    pub fn kill(&self) {
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(child) = guard.as_mut() {
                kill_process_tree(child.id());
                let _ = child.kill();
            }
        }
    }
}

/// Terminate the shell AND any subprocesses it spawned so tools like `samtools`
/// or `python` do not stay alive after Kill is clicked.
fn kill_process_tree(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("pkill")
            .args(["-KILL", "-P", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Stream lines from any byte reader using lossy UTF-8 decoding so a non-UTF-8
/// byte never aborts reading or stalls a running command.
fn stream_lossy_lines<R: std::io::Read>(reader: R, mut on_line: impl FnMut(String)) {
    let mut buf_reader = BufReader::new(reader);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match buf_reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                while matches!(bytes.last(), Some(b'\n' | b'\r')) {
                    bytes.pop();
                }
                let text = String::from_utf8_lossy(&bytes);
                on_line(strip_ansi(&text));
            }
            Err(_) => break,
        }
    }
}

/// Resolve a `cd <target>` command against `cwd`, returning `Some(new_dir)` if
/// the command is a standalone directory change.
pub fn parse_cd_target(command: &str, cwd: &Path) -> Option<Result<PathBuf, String>> {
    let trimmed = command.trim();
    let rest = if trimmed == "cd" {
        ""
    } else if let Some(after) = trimmed.strip_prefix("cd ") {
        after.trim()
    } else {
        return None;
    };
    // Let compound commands like `cd sub && ls` run in the shell instead.
    if rest.contains("&&") || rest.contains(';') || rest.contains('|') {
        return None;
    }
    let target = if rest.is_empty() || rest == "~" {
        dirs::home_dir().unwrap_or_else(|| cwd.to_path_buf())
    } else {
        let unquoted = rest.trim_matches('"').trim_matches('\'');
        let p = Path::new(unquoted);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd.join(p)
        }
    };
    match std::fs::canonicalize(&target) {
        Ok(canon) if canon.is_dir() => Some(Ok(clean_windows_verbatim(canon))),
        Ok(_) => Some(Err(format!("Not a directory: {}", target.display()))),
        Err(err) => Some(Err(format!("Cannot cd to {}: {err}", target.display()))),
    }
}

#[cfg(target_os = "windows")]
fn clean_windows_verbatim(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

#[cfg(not(target_os = "windows"))]
fn clean_windows_verbatim(path: PathBuf) -> PathBuf {
    path
}

fn build_shell_command(command: &str, cwd: &Path) -> Command {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        use std::os::windows::process::CommandExt as _;
        let mut c = Command::new("powershell");
        c.args(["-NoLogo", "-NoProfile", "-Command", command]);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };

    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };

    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn worker(
    commands: mpsc::Receiver<TermCommand>,
    events: UnboundedSender<TermEvent>,
    active_child: Arc<Mutex<Option<Child>>>,
) {
    while let Ok(TermCommand::Run { command, cwd }) = commands.recv() {
        let started = Instant::now();
        let _ = events.unbounded_send(TermEvent::Started {
            command: command.clone(),
        });

        if let Some(cd_res) = parse_cd_target(&command, &cwd) {
            match cd_res {
                Ok(new_dir) => {
                    let _ = events.unbounded_send(TermEvent::CwdChanged(new_dir));
                    let _ = events.unbounded_send(TermEvent::Finished {
                        exit_code: Some(0),
                        killed: false,
                        elapsed: started.elapsed(),
                    });
                }
                Err(msg) => {
                    let _ = events.unbounded_send(TermEvent::Stderr(format!("{msg}\n")));
                    let _ = events.unbounded_send(TermEvent::Finished {
                        exit_code: Some(1),
                        killed: false,
                        elapsed: started.elapsed(),
                    });
                }
            }
            continue;
        }

        let mut cmd = build_shell_command(&command, &cwd);
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = events.unbounded_send(TermEvent::Stderr(format!(
                    "Cannot start shell command: {error}\n"
                )));
                let _ = events.unbounded_send(TermEvent::Finished {
                    exit_code: None,
                    killed: false,
                    elapsed: started.elapsed(),
                });
                continue;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        if let Ok(mut guard) = active_child.lock() {
            *guard = Some(child);
        }

        let out_tx = events.clone();
        let out_handle = std::thread::spawn(move || {
            if let Some(pipe) = stdout {
                stream_lossy_lines(pipe, |clean| {
                    let _ = out_tx.unbounded_send(TermEvent::Stdout(format!("{clean}\n")));
                });
            }
        });

        let err_tx = events.clone();
        let err_handle = std::thread::spawn(move || {
            if let Some(pipe) = stderr {
                stream_lossy_lines(pipe, |clean| {
                    let _ = err_tx.unbounded_send(TermEvent::Stderr(format!("{clean}\n")));
                });
            }
        });

        let _ = out_handle.join();
        let _ = err_handle.join();

        let status = active_child
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
            .and_then(|mut child| child.wait().ok());

        let exit_code = status.and_then(|s| s.code());
        let killed = status.is_some() && exit_code.is_none();
        let _ = events.unbounded_send(TermEvent::Finished {
            exit_code,
            killed,
            elapsed: started.elapsed(),
        });
    }
}

/// Remove ANSI CSI escape sequences so CLI output renders cleanly.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_color_sequences() {
        assert_eq!(strip_ansi("\x1b[32mPASS\x1b[0m 42"), "PASS 42");
        assert_eq!(strip_ansi("plain text"), "plain text");
    }

    #[test]
    fn parses_standalone_cd_and_leaves_compound_commands_for_shell() {
        let dir = std::env::temp_dir();
        let res = parse_cd_target("cd .", &dir).unwrap().unwrap();
        assert!(res.is_dir());
        assert!(parse_cd_target("cd sub && ls", &dir).is_none());
        assert!(parse_cd_target("echo hello", &dir).is_none());
    }

    #[test]
    fn executes_command_and_streams_stdout() {
        use futures::StreamExt as _;
        let (term, mut events) = Terminal::start();
        let cwd = std::env::temp_dir();
        term.run("echo biolang_term_ok".to_string(), cwd);

        let mut stdout = String::new();
        let exit = futures::executor::block_on(async {
            loop {
                match events.next().await.expect("terminal ended early") {
                    TermEvent::Stdout(line) => stdout.push_str(&line),
                    TermEvent::Finished { exit_code, .. } => return exit_code,
                    _ => {}
                }
            }
        });
        assert_eq!(exit, Some(0));
        assert!(
            stdout.contains("biolang_term_ok"),
            "unexpected stdout: {stdout:?}"
        );
    }

    #[test]
    fn lossy_reader_continues_past_non_utf8_bytes() {
        let raw: &[u8] = b"line one \xff\xfe bad\r\nline two ok\n";
        let mut lines = Vec::new();
        stream_lossy_lines(raw, |line| lines.push(line));
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("line one "));
        assert_eq!(lines[1], "line two ok");
    }
}
