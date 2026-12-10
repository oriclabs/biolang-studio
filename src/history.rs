//! Command history for the REPL line: Up and Down walk through what was run.

use std::path::{Path, PathBuf};

/// Entries kept. Old ones fall off the front.
const MAX_ENTRIES: usize = 1_000;

fn history_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("biolang-studio").join("history.json"))
}

#[derive(Default)]
pub struct History {
    entries: Vec<String>,
    /// The entry being shown, when walking; `None` means the line is the
    /// user's own draft.
    position: Option<usize>,
    /// What was typed before walking began, given back on the way down.
    draft: String,
}

impl History {
    /// Load saved REPL history from the studio's config directory, or start
    /// empty if none exists or it cannot be read.
    pub fn load() -> Self {
        history_file()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    /// Load REPL history scoped to project folder `root`, falling back to the
    /// global history when no project is open.
    pub fn load_for_project(root: Option<&Path>) -> Self {
        let path = root
            .and_then(|dir| crate::settings::project_file(dir, "history.json"))
            .filter(|p| p.exists())
            .or_else(history_file);
        path.map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    fn load_from(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut entries) = serde_json::from_str::<Vec<String>>(&text) else {
            return Self::default();
        };
        if entries.len() > MAX_ENTRIES {
            let excess = entries.len() - MAX_ENTRIES;
            entries.drain(..excess);
        }
        Self {
            entries,
            position: None,
            draft: String::new(),
        }
    }

    /// Persist the current history to the studio's config directory. Failing
    /// to save history is not worth interrupting anyone for, so errors are
    /// dropped.
    pub fn save(&self) {
        if let Some(path) = history_file() {
            self.save_to(&path);
        }
    }

    /// Persist REPL history to the active project's history file (and global
    /// history when no project folder is open).
    pub fn save_for_project(&self, root: Option<&Path>) {
        if let Some(path) = root.and_then(|dir| crate::settings::project_file(dir, "history.json")) {
            self.save_to(&path);
        } else {
            self.save();
        }
    }

    fn save_to(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&self.entries) {
            let _ = std::fs::write(path, json);
        }
    }
    /// Record a command that was run. Running the same thing twice in a row
    /// is one entry, as in a shell.
    pub fn push(&mut self, command: &str) {
        self.position = None;
        self.draft.clear();
        if command.trim().is_empty() || self.entries.last().is_some_and(|last| last == command) {
            return;
        }
        self.entries.push(command.to_string());
        if self.entries.len() > MAX_ENTRIES {
            let excess = self.entries.len() - MAX_ENTRIES;
            self.entries.drain(..excess);
        }
    }

    /// The older entry to show, given what the line holds now. `None` at the
    /// oldest entry, or when there is no history.
    pub fn previous(&mut self, current: &str) -> Option<&str> {
        let position = match self.position {
            None => {
                let newest = self.entries.len().checked_sub(1)?;
                self.draft = current.to_string();
                newest
            }
            Some(position) => position.checked_sub(1)?,
        };
        self.position = Some(position);
        Some(&self.entries[position])
    }

    /// The newer entry to show; past the newest, the draft comes back. `None`
    /// when not walking.
    pub fn next(&mut self) -> Option<&str> {
        let position = self.position? + 1;
        if position < self.entries.len() {
            self.position = Some(position);
            Some(&self.entries[position])
        } else {
            self.position = None;
            Some(&self.draft)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_back_and_forward_and_returns_the_draft() {
        let mut history = History::default();
        history.push("let a = 1");
        history.push("a + 1");

        assert_eq!(history.previous("half typed"), Some("a + 1"));
        assert_eq!(history.previous("a + 1"), Some("let a = 1"));
        // At the oldest entry Up does nothing.
        assert_eq!(history.previous("let a = 1"), None);
        assert_eq!(history.next(), Some("a + 1"));
        assert_eq!(history.next(), Some("half typed"));
        // Back on the draft, Down does nothing.
        assert_eq!(history.next(), None);
    }

    #[test]
    fn an_empty_history_does_nothing() {
        let mut history = History::default();
        assert_eq!(history.previous("x"), None);
        assert_eq!(history.next(), None);
    }

    #[test]
    fn repeats_and_blanks_are_not_recorded() {
        let mut history = History::default();
        history.push("a");
        history.push("a");
        history.push("   ");
        assert_eq!(history.previous(""), Some("a"));
        assert_eq!(history.previous("a"), None);
    }

    #[test]
    fn running_a_command_ends_the_walk() {
        let mut history = History::default();
        history.push("a");
        history.push("b");
        assert_eq!(history.previous(""), Some("b"));
        assert_eq!(history.previous("b"), Some("a"));
        history.push("c");
        // The walk starts again from the newest entry.
        assert_eq!(history.previous(""), Some("c"));
        assert_eq!(history.previous("c"), Some("b"));
    }

    #[test]
    fn keeps_a_bounded_number_of_entries() {
        let mut history = History::default();
        for index in 0..MAX_ENTRIES + 10 {
            history.push(&index.to_string());
        }
        assert_eq!(history.entries.len(), MAX_ENTRIES);
        let newest = (MAX_ENTRIES + 9).to_string();
        assert_eq!(history.previous(""), Some(newest.as_str()));
    }

    #[test]
    fn saves_and_reloads_entries_from_disk() {
        let dir = std::env::temp_dir().join(format!("biolang-studio-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("history.json");

        let mut history = History::default();
        history.push("let x = 1");
        history.push("println(\"a\\nb\")");
        history.save_to(&path);

        let mut reloaded = History::load_from(&path);
        assert_eq!(reloaded.previous(""), Some("println(\"a\\nb\")"));
        assert_eq!(reloaded.previous(""), Some("let x = 1"));
        assert_eq!(reloaded.previous(""), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
