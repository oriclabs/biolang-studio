// A release build is a GUI application: without this Windows opens a console
// window behind it. Debug builds keep the console for panics and logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use biolang_studio::{app, settings};
use gpui_kit::{px, size, App, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions};

#[cfg(target_os = "macos")]
macro_rules! primary {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}

#[cfg(not(target_os = "macos"))]
macro_rules! primary {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

fn keybindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("f5", app::RunScript, None),
        KeyBinding::new(primary!("enter"), app::RunSelection, None),
        KeyBinding::new("shift-f5", app::StopRun, None),
        KeyBinding::new(primary!("s"), app::SaveFile, None),
        KeyBinding::new(primary!("o"), app::OpenFile, None),
        KeyBinding::new(primary!("shift-o"), app::OpenFolder, None),
        KeyBinding::new(primary!("n"), app::NewFile, None),
        KeyBinding::new(primary!("w"), app::CloseTab, None),
        KeyBinding::new("shift-alt-f", app::FormatDocument, None),
        KeyBinding::new(primary!("shift-f"), app::FindInFiles, None),
        KeyBinding::new(primary!("shift-p"), app::OpenPalette, None),
        KeyBinding::new(primary!("l"), app::ClearConsole, None),
        KeyBinding::new(
            "ctrl-space",
            gpui_kit::component::input::ShowCompletions,
            Some("Input && mode == editor"),
        ),
        KeyBinding::new(
            "f12",
            gpui_kit::component::input::GoToDefinition,
            Some("Input && mode == editor"),
        ),
        KeyBinding::new(
            primary!("k"),
            gpui_kit::component::input::ShowHover,
            Some("Input && mode == editor"),
        ),
        // Only in the REPL, Terminal, and Command Palette input lines. Bound
        // after the toolkit's own keys, so these win over cursor movement there.
        KeyBinding::new("up", app::HistoryPrevious, Some("Repl > Input")),
        KeyBinding::new("down", app::HistoryNext, Some("Repl > Input")),
        KeyBinding::new("up", app::TermHistoryPrevious, Some("Term > Input")),
        KeyBinding::new("down", app::TermHistoryNext, Some("Term > Input")),
        KeyBinding::new("escape", app::ClosePalette, Some("Palette")),
        KeyBinding::new("up", app::PalettePrev, Some("Palette > Input")),
        KeyBinding::new("down", app::PaletteNext, Some("Palette > Input")),
    ]
}

fn main() {
    // `biolang-studio [--run] [folder] [file ...]`. Opening a folder changes
    // the working directory, so relative paths are resolved before that
    // happens. `--run` runs the script that ends up in front.
    let run = std::env::args_os().skip(1).any(|argument| argument == "--run");
    let targets: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .filter(|argument| argument != "--run")
        .map(PathBuf::from)
        .map(|path| std::path::absolute(&path).unwrap_or(path))
        .collect();

    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        cx.bind_keys(keybindings());

        // The window's menu bar reads its own copy; `Menu` is not `Clone`.
        gpui_kit::component::GlobalState::global_mut(cx)
            .set_app_menus(app::menus().into_iter().map(|menu| menu.owned()).collect());
        cx.set_menus(app::menus());
        match settings::load_theme() {
            Some(mode) => gpui_kit::component::Theme::change(mode, None, cx),
            None => gpui_kit::component::Theme::sync_system_appearance(None, cx),
        }

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1440.), px(900.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("BioLang Studio".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| app::Studio::new(targets, run, window, cx))
        })
        .expect("failed to open the BioLang Studio window");
        // One window: closing it ends the application.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keybindings_parse_cleanly() {
        assert!(!keybindings().is_empty());
        // Verify macOS keystroke syntax parses as well, regardless of host OS.
        let _ = KeyBinding::new("cmd-enter", app::RunSelection, None);
        let _ = KeyBinding::new("cmd-shift-o", app::OpenFolder, None);
    }
}
