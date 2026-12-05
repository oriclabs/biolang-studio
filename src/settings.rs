//! What the studio remembers between launches: theme, sidebar tab, and the
//! last opened workspace folder, tabs, and Pipe X-Ray toggle.

use std::path::{Path, PathBuf};

use gpui_kit::component::ThemeMode;
use serde::{Deserialize, Serialize};

/// Cap on saved open tabs so restoring a session stays fast.
const MAX_SAVED_TABS: usize = 24;

fn setting_file(name: &str) -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("biolang-studio").join(name))
}

fn theme_file() -> Option<PathBuf> {
    setting_file("theme")
}

/// The sidebar tab that was open last, as the word it was saved under.
pub fn load_sidebar() -> Option<String> {
    let text = std::fs::read_to_string(setting_file("sidebar")?).ok()?;
    Some(text.trim().to_string())
}

pub fn save_sidebar(word: &str) {
    let Some(path) = setting_file("sidebar") else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, word);
}

/// The saved theme, or `None` to follow the system.
pub fn load_theme() -> Option<ThemeMode> {
    parse(&std::fs::read_to_string(theme_file()?).ok()?)
}

/// Remember `mode`; `None` means follow the system. Failing to save a
/// preference is not worth interrupting anyone for, so errors are dropped.
pub fn save_theme(mode: Option<ThemeMode>) {
    let Some(path) = theme_file() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, word(mode));
}

fn default_true() -> bool {
    true
}

fn default_layout() -> String {
    "workbench".to_string()
}

/// Stable 64-bit FNV-1a key for a project root path so each folder remembers
/// its own open tabs, active tab, layout mode, Pipe X-Ray state, and REPL history.
pub fn project_key(root: &Path) -> String {
    let raw = root.to_string_lossy();
    let normalized = if cfg!(target_os = "windows") {
        raw.trim_end_matches(['\\', '/']).to_ascii_lowercase()
    } else {
        raw.trim_end_matches('/').to_string()
    };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in normalized.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn project_file(root: &Path, suffix: &str) -> Option<PathBuf> {
    Some(
        dirs::config_dir()?
            .join("biolang-studio")
            .join("projects")
            .join(format!("{}.{suffix}", project_key(root))),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenTab {
    pub path: PathBuf,
    /// True when a tabular file was explicitly opened as plain text.
    #[serde(default)]
    pub as_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceState {
    #[serde(default)]
    pub workspace: Option<PathBuf>,
    #[serde(default)]
    pub open_tabs: Vec<OpenTab>,
    #[serde(default)]
    pub active_tab: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub trace_pipes: bool,
    #[serde(default = "default_layout")]
    pub layout: String,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            workspace: None,
            open_tabs: Vec::new(),
            active_tab: None,
            trace_pipes: true,
            layout: default_layout(),
        }
    }
}

pub fn load_workspace() -> WorkspaceState {
    setting_file("workspace.json")
        .map(|path| load_workspace_from(&path))
        .unwrap_or_default()
}

fn load_workspace_from(path: &Path) -> WorkspaceState {
    let Ok(text) = std::fs::read_to_string(path) else {
        return WorkspaceState::default();
    };
    let mut state: WorkspaceState = serde_json::from_str(&text).unwrap_or_default();
    if state.open_tabs.len() > MAX_SAVED_TABS {
        state.open_tabs.truncate(MAX_SAVED_TABS);
    }
    state
}

pub fn save_workspace(state: &WorkspaceState) {
    if let Some(path) = setting_file("workspace.json") {
        save_workspace_to(state, &path);
    }
    if let Some(root) = &state.workspace {
        save_project_workspace(root, state);
    }
}

/// Load the last saved workspace state specifically for project folder `root`,
/// if the user has opened it before.
pub fn load_project_workspace(root: &Path) -> Option<WorkspaceState> {
    let path = project_file(root, "json")?;
    path.exists().then(|| load_workspace_from(&path))
}

/// Save per-project workspace state (tabs, active tab, layout, Pipe X-Ray).
pub fn save_project_workspace(root: &Path, state: &WorkspaceState) {
    if let Some(path) = project_file(root, "json") {
        save_workspace_to(state, &path);
    }
}

fn save_workspace_to(state: &WorkspaceState, path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut trimmed = state.clone();
    if trimmed.open_tabs.len() > MAX_SAVED_TABS {
        trimmed.open_tabs.truncate(MAX_SAVED_TABS);
    }
    if let Ok(json) = serde_json::to_string_pretty(&trimmed) {
        let _ = std::fs::write(path, json);
    }
}

fn word(mode: Option<ThemeMode>) -> &'static str {
    match mode {
        Some(ThemeMode::Light) => "light",
        Some(ThemeMode::Dark) => "dark",
        None => "system",
    }
}

fn parse(text: &str) -> Option<ThemeMode> {
    match text.trim() {
        "light" => Some(ThemeMode::Light),
        "dark" => Some(ThemeMode::Dark),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_theme_reads_back_as_itself() {
        for mode in [Some(ThemeMode::Light), Some(ThemeMode::Dark), None] {
            assert_eq!(parse(word(mode)), mode);
        }
        assert_eq!(parse("anything else"), None);
    }

    #[test]
    fn workspace_state_round_trips_and_caps_tabs() {
        let dir =
            std::env::temp_dir().join(format!("biolang-studio-workspace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("workspace.json");

        let tabs: Vec<OpenTab> = (0..MAX_SAVED_TABS + 5)
            .map(|i| OpenTab {
                path: PathBuf::from(format!("/project/script_{i}.bl")),
                as_text: i % 2 == 0,
            })
            .collect();
        let state = WorkspaceState {
            workspace: Some(PathBuf::from("/project")),
            open_tabs: tabs,
            active_tab: Some(PathBuf::from("/project/script_1.bl")),
            trace_pipes: false,
            layout: "analysis".to_string(),
        };
        save_workspace_to(&state, &path);

        let loaded = load_workspace_from(&path);
        assert_eq!(loaded.workspace, state.workspace);
        assert_eq!(loaded.active_tab, state.active_tab);
        assert!(!loaded.trace_pipes);
        assert_eq!(loaded.layout, "analysis");
        assert_eq!(loaded.open_tabs.len(), MAX_SAVED_TABS);
        assert_eq!(loaded.open_tabs[0].path, PathBuf::from("/project/script_0.bl"));
        assert!(loaded.open_tabs[0].as_text);
        assert_ne!(
            project_key(Path::new("/project/alpha")),
            project_key(Path::new("/project/beta"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
