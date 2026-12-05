//! Lightweight Git status, diff, staging, and commit helpers for the Studio
//! Git sidebar tab, backed directly by the system `git` binary.

use std::path::Path;
use std::process::Command;

/// Maximum diff lines displayed in the inline sidebar preview.
const MAX_DIFF_LINES: usize = 250;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitEntry {
    pub path: String,
    pub index_status: char,
    pub worktree_status: char,
}

impl GitEntry {
    pub fn is_staged(&self) -> bool {
        !matches!(self.index_status, ' ' | '?')
    }

    pub fn is_unstaged(&self) -> bool {
        self.worktree_status != ' '
    }

    pub fn is_untracked(&self) -> bool {
        self.index_status == '?' && self.worktree_status == '?'
    }

    pub fn badge(&self) -> String {
        if self.is_untracked() {
            "?".to_string()
        } else {
            let mut s = String::new();
            if self.index_status != ' ' {
                s.push(self.index_status);
            }
            if self.worktree_status != ' ' && self.worktree_status != self.index_status {
                s.push(self.worktree_status);
            }
            if s.is_empty() {
                "M".to_string()
            } else {
                s
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GitStatus {
    pub is_repo: bool,
    pub branch: String,
    pub entries: Vec<GitEntry>,
}

fn git_cmd(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Inspect `root` with `git status --porcelain=v1 -b`.
pub fn status(root: &Path) -> GitStatus {
    let Ok(output) = git_cmd(root)
        .args(["status", "--porcelain=v1", "-b"])
        .output()
    else {
        return GitStatus::default();
    };
    if !output.status.success() {
        return GitStatus::default();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (branch, entries) = parse_porcelain(&text);
    GitStatus {
        is_repo: true,
        branch,
        entries,
    }
}

/// Parse `git status --porcelain=v1 -b` output into `(branch, entries)`.
pub fn parse_porcelain(output: &str) -> (String, Vec<GitEntry>) {
    let mut branch = String::new();
    let mut entries = Vec::new();
    for raw in output.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("## ") {
            branch = parse_branch_header(rest);
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let mut chars = line.chars();
        let index_status = chars.next().unwrap_or(' ');
        let worktree_status = chars.next().unwrap_or(' ');
        let path_raw = &line[3..];
        // Handle renames (`old -> new`) by displaying the destination path.
        let path = path_raw
            .rsplit_once(" -> ")
            .map(|(_, new)| new)
            .unwrap_or(path_raw)
            .trim_matches('"')
            .to_string();
        entries.push(GitEntry {
            path,
            index_status,
            worktree_status,
        });
    }
    (branch, entries)
}

fn parse_branch_header(header: &str) -> String {
    let stripped = header
        .strip_prefix("No commits yet on ")
        .or_else(|| header.strip_prefix("Initial commit on "))
        .unwrap_or(header);
    stripped
        .split("...")
        .next()
        .unwrap_or(stripped)
        .trim()
        .to_string()
}

/// Unified diff preview for `rel_path` (staged or unstaged), capped at
/// [`MAX_DIFF_LINES`].
pub fn diff(root: &Path, rel_path: &str, staged: bool) -> String {
    let mut args = vec!["diff", "--no-color"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(rel_path);
    let Ok(output) = git_cmd(root).args(args).output() else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines: Vec<&str> = text.lines().take(MAX_DIFF_LINES).collect();
    if text.lines().count() > MAX_DIFF_LINES {
        lines.push("… (diff truncated)");
    }
    lines.join("\n")
}

pub fn stage(root: &Path, rel_path: &str) -> Result<(), String> {
    run_git(root, &["add", "--", rel_path]).map(|_| ())
}

pub fn unstage(root: &Path, rel_path: &str) -> Result<(), String> {
    run_git(root, &["reset", "HEAD", "--", rel_path]).map(|_| ())
}

pub fn stage_all(root: &Path) -> Result<(), String> {
    run_git(root, &["add", "-A"]).map(|_| ())
}

pub fn commit(root: &Path, message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Enter a commit message first".to_string());
    }
    run_git(root, &["commit", "-m", trimmed])
}

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = git_cmd(root)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run git: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !stderr.is_empty() { stderr } else { stdout })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_branch_and_statuses() {
        let sample = "\
## main...origin/main [ahead 1]
M  src/app.rs
 M README.md
MM src/table.rs
A  src/new.rs
R  old.bl -> renamed.bl
?? scratch.bl
";
        let (branch, entries) = parse_porcelain(sample);
        assert_eq!(branch, "main");
        assert_eq!(entries.len(), 6);

        assert!(entries[0].is_staged());
        assert!(!entries[0].is_unstaged());
        assert_eq!(entries[0].badge(), "M");

        assert!(!entries[1].is_staged());
        assert!(entries[1].is_unstaged());
        assert_eq!(entries[1].path, "README.md");

        assert!(entries[2].is_staged() && entries[2].is_unstaged());
        assert_eq!(entries[4].path, "renamed.bl");
        assert!(entries[5].is_untracked());
        assert_eq!(entries[5].badge(), "?");
    }

    #[test]
    fn handles_unborn_branch_header() {
        let (branch, entries) = parse_porcelain("## No commits yet on main\n?? Cargo.toml\n");
        assert_eq!(branch, "main");
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn runs_status_stage_diff_and_commit_in_temp_repo() {
        let dir = std::env::temp_dir().join(format!("biolang-studio-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert!(!status(&dir).is_repo);

        if run_git(&dir, &["init", "-b", "main"]).is_err() {
            // Skip cleanly if git isn't installed in some minimal environment.
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let _ = run_git(&dir, &["config", "user.email", "test@biolang.dev"]);
        let _ = run_git(&dir, &["config", "user.name", "BioLang Test"]);

        std::fs::write(dir.join("a.bl"), "let x = 1\n").unwrap();
        let st = status(&dir);
        assert!(st.is_repo);
        assert_eq!(st.entries.len(), 1);
        assert!(st.entries[0].is_untracked());

        stage(&dir, "a.bl").unwrap();
        assert!(status(&dir).entries[0].is_staged());

        commit(&dir, "initial").unwrap();
        assert!(status(&dir).entries.is_empty());

        std::fs::write(dir.join("a.bl"), "let x = 2\n").unwrap();
        let d = diff(&dir, "a.bl", false);
        assert!(d.contains("-let x = 1"));
        assert!(d.contains("+let x = 2"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
