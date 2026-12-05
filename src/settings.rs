//! What the studio remembers between launches: the theme and the sidebar tab.
//!
//! Each is one word in its own small file. That is two files rather than a
//! settings format because neither value has structure to describe.

use std::path::PathBuf;

use gpui_kit::component::ThemeMode;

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
}
