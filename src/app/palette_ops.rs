use super::*;

impl Studio {
    // ---- command palette -------------------------------------------------

    pub(super) fn open_palette(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_input.update(cx, |input, cx| {
            input.set_value("@", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn new_bio_project(&mut self, _: &NewBioProject, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_input.update(cx, |input, cx| {
            input.set_value("New Project:", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn scaffold_project(
        &mut self,
        template_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(template) = crate::templates::TEMPLATES.get(template_index) else {
            return;
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("Choose folder for {}", template.name).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(parent) = paths.into_iter().next() else {
                return;
            };
            let dest = parent.join(format!("biolang-{}", template.id));
            let res = crate::templates::scaffold(template, &dest);
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(entry) => {
                    this.set_workspace(dest, cx);
                    this.open_path(&entry, false, window, cx);
                    this.status = format!("Created {} project", template.name).into();
                    cx.notify();
                }
                Err(error) => {
                    this.status = format!("Cannot create project: {error}").into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn close_palette(&mut self, _: &ClosePalette, _: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette_open = false;
            self.focus_editor = true;
            cx.notify();
        }
    }

    pub(super) fn palette_catalog(&self, cx: &App) -> Vec<crate::palette::PaletteItem> {
        use crate::palette::{PaletteItem, PaletteTarget};
        let cmd = |category: &'static str,
                   label: &str,
                   shortcut: &str,
                   id: &'static str| PaletteItem {
            category,
            label: label.to_string(),
            shortcut: shortcut.to_string(),
            target: PaletteTarget::Command(id),
        };
        let mut items = vec![
            cmd("Run", "Run Script / Run All Cells", "F5", "run"),
            cmd("Run", "Run Line, Selection, or Cell", &primary_shortcut("Enter"), "step"),
            cmd("Run", "Stop Run", "Shift+F5", "stop"),
            cmd("Run", "Restart Session", "", "restart"),
            cmd("Run", "Toggle Pipe X-Ray", "", "xray"),
            cmd("File", "New File", &primary_shortcut("N"), "new_file"),
            cmd("File", "New Notebook (.bln)", "", "new_nb"),
            cmd("File", "Open File…", &primary_shortcut("O"), "open_file"),
            cmd("File", "Open Folder…", &primary_shortcut("Shift+O"), "open_folder"),
            cmd("File", "Save", &primary_shortcut("S"), "save"),
            cmd("File", "Close Tab", &primary_shortcut("W"), "close_tab"),
            cmd("Edit", "Format Document", "Shift+Alt+F", "format"),
            cmd("Edit", "Find in Files", &primary_shortcut("Shift+F"), "find_in_files"),
            cmd("View", "Open Genome Browser", "", "genome"),
            cmd("View", "Open Bio API Client", "", "api_client"),
            cmd("View", "Show Run History", "", "show_history"),
            cmd("Run", "Export Session Log (.bl)", "", "export_history"),
            cmd("View", "Layout: Standard (4-Pane)", "", "layout_simple"),
            cmd("View", "Layout: Workbench (All Tools)", "", "layout_workbench"),
            cmd("View", "Layout: Analysis", "", "layout_analysis"),
            cmd("View", "Layout: Focus", "", "layout_focus"),
            cmd("View", "Theme: Light", "", "theme_light"),
            cmd("View", "Theme: Dark", "", "theme_dark"),
            cmd("View", "Theme: Match System", "", "theme_system"),
            cmd("View", "Clear Console", &primary_shortcut("L"), "clear_console"),
            cmd("View", "Clear Tables and Plots", "", "clear_results"),
            cmd("Help", "Keyboard Shortcuts & Guide", "", "help_shortcuts"),
            cmd("Help", "About BioLang Studio", "", "help_about"),
        ];
        for (idx, tpl) in crate::templates::TEMPLATES.iter().enumerate() {
            items.push(PaletteItem {
                category: "Project",
                label: format!("New Project: {}", tpl.name),
                shortcut: String::new(),
                target: PaletteTarget::Template(idx),
            });
        }
        // Symbols in the active script or notebook (filterable with `@`).
        if let Some(doc) = self.active_doc() {
            match &doc.kind {
                DocKind::Script { editor, .. } => {
                    let source = editor.read(cx).value().to_string();
                    for def in crate::editor_lsp::scan_definitions(&source) {
                        let (line, col) = crate::editor_lsp::line_col_of(&source, def.name_range.start);
                        items.push(PaletteItem {
                            category: "Symbol",
                            label: format!("{} {}", def.kind, def.name),
                            shortcut: format!(":{line}"),
                            target: PaletteTarget::Symbol { line, col },
                        });
                    }
                }
                DocKind::Notebook(nb) => {
                    for (cell_ix, cell) in nb.cells.iter().enumerate() {
                        let text = cell.editor.read(cx).value().to_string();
                        if cell.kind == crate::notebook::CellKind::Markdown {
                            if let Some(heading) = text
                                .lines()
                                .map(str::trim)
                                .find(|line| line.starts_with('#'))
                            {
                                items.push(PaletteItem {
                                    category: "Symbol",
                                    label: heading.trim_start_matches('#').trim().to_string(),
                                    shortcut: format!("cell {}", cell_ix + 1),
                                    target: PaletteTarget::NotebookCell(cell_ix),
                                });
                            }
                        } else {
                            for def in crate::editor_lsp::scan_definitions(&text) {
                                if matches!(def.kind, "fn" | "pipeline" | "struct" | "enum") {
                                    items.push(PaletteItem {
                                        category: "Symbol",
                                        label: format!("{} {}", def.kind, def.name),
                                        shortcut: format!("cell {}", cell_ix + 1),
                                        target: PaletteTarget::NotebookCell(cell_ix),
                                    });
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for (index, doc) in self.docs.iter().enumerate() {
            items.push(PaletteItem {
                category: "Tab",
                label: doc.title(),
                shortcut: String::new(),
                target: PaletteTarget::Tab(index),
            });
        }
        for entry in &self.entries {
            if !entry.is_dir {
                items.push(PaletteItem {
                    category: "File",
                    label: entry.name.clone(),
                    shortcut: String::new(),
                    target: PaletteTarget::File(entry.path.clone()),
                });
            }
        }
        items
    }

    pub(super) fn palette_matches(&self, cx: &App) -> Vec<crate::palette::PaletteItem> {
        let query = self.palette_input.read(cx).value().to_string();
        crate::palette::filter(&self.palette_catalog(cx), &query)
    }

    pub(super) fn palette_prev(&mut self, _: &PalettePrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.palette_selected > 0 {
            self.palette_selected -= 1;
            cx.notify();
        }
    }

    pub(super) fn palette_next(&mut self, _: &PaletteNext, _: &mut Window, cx: &mut Context<Self>) {
        let len = self.palette_matches(cx).len();
        if len > 0 && self.palette_selected + 1 < len {
            self.palette_selected += 1;
            cx.notify();
        }
    }

    pub(super) fn execute_palette_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.palette_matches(cx);
        let Some(item) = matches.get(self.palette_selected).cloned() else {
            self.palette_open = false;
            cx.notify();
            return;
        };
        self.execute_palette_item(item, window, cx);
    }

    pub(super) fn execute_palette_item(
        &mut self,
        item: crate::palette::PaletteItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::palette::PaletteTarget;
        self.palette_open = false;
        match item.target {
            PaletteTarget::Tab(index) => self.activate(index, cx),
            PaletteTarget::File(path) => self.open_path(&path, false, window, cx),
            PaletteTarget::Symbol { line, col } => {
                if let Some(editor) = self.active_editor() {
                    let pos = Position::new(line.saturating_sub(1) as u32, col as u32);
                    editor.update(cx, |editor, cx| {
                        editor.set_cursor_position(pos, window, cx);
                        editor.focus(window, cx);
                    });
                }
            }
            PaletteTarget::NotebookCell(cell_ix) => {
                if let Some(doc) = self.docs.get_mut(self.active) {
                    if let DocKind::Notebook(nb) = &mut doc.kind {
                        if cell_ix < nb.cells.len() {
                            nb.selected = cell_ix;
                        }
                    }
                }
            }
            PaletteTarget::Template(idx) => self.scaffold_project(idx, window, cx),
            PaletteTarget::Command(id) => match id {
                "run" => self.run_script(&RunScript, window, cx),
                "step" => self.run_selection(&RunSelection, window, cx),
                "stop" => self.stop_run(&StopRun, window, cx),
                "restart" => self.restart_session(&RestartSession, window, cx),
                "xray" => self.toggle_pipe_trace(&TogglePipeTrace, window, cx),
                "new_file" => self.new_file(&NewFile, window, cx),
                "new_nb" => self.new_notebook(&NewNotebook, window, cx),
                "open_file" => self.open_file(&OpenFile, window, cx),
                "open_folder" => self.open_folder(&OpenFolder, window, cx),
                "save" => self.save_file(&SaveFile, window, cx),
                "close_tab" => self.close_tab(&CloseTab, window, cx),
                "format" => self.format_document(&FormatDocument, window, cx),
                "find_in_files" => self.find_in_files(&FindInFiles, window, cx),
                "genome" => self.open_genome_browser(&OpenGenomeBrowser, window, cx),
                "api_client" => self.open_api_client(&OpenApiClient, window, cx),
                "show_history" => {
                    if self.layout == LayoutMode::Focus || self.layout == LayoutMode::Simple {
                        self.layout = LayoutMode::Workbench;
                    }
                    self.inspector = InspectorTab::History;
                }
                "export_history" => self.export_run_history(window, cx),
                "layout_simple" => self.set_layout(LayoutMode::Simple, cx),
                "layout_workbench" => self.set_layout(LayoutMode::Workbench, cx),
                "layout_analysis" => self.set_layout(LayoutMode::Analysis, cx),
                "layout_focus" => self.set_layout(LayoutMode::Focus, cx),
                "theme_light" => Self::set_theme(Some(ThemeMode::Light), window, cx),
                "theme_dark" => Self::set_theme(Some(ThemeMode::Dark), window, cx),
                "theme_system" => Self::set_theme(None, window, cx),
                "clear_console" => self.clear_console(&ClearConsole, window, cx),
                "clear_results" => self.clear_results(&ClearResults, window, cx),
                "help_shortcuts" => {
                    self.help_modal = Some(HelpModal::Shortcuts);
                }
                "help_about" => {
                    self.help_modal = Some(HelpModal::About);
                }
                _ => {}
            },
        }
        cx.notify();
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let border = theme.border;
        let muted = theme.muted_foreground;
        let active_bg = theme.list_active;
        let hover_bg = theme.list_hover;
        let muted_bg = theme.muted;
        let mono = theme.mono_font_family.clone();

        let matches = self.palette_matches(cx);
        let selected = self.palette_selected.min(matches.len().saturating_sub(1));

        let rows: Vec<_> = matches
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let is_selected = index == selected;
                let item_clone = item.clone();
                h_flex()
                    .id(("pal-item", index))
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .when(is_selected, |row| row.bg(active_bg))
                    .hover(move |row| row.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.execute_palette_item(item_clone.clone(), window, cx)
                    }))
                    .child(
                        div()
                            .px_1p5()
                            .rounded_sm()
                            .bg(muted_bg)
                            .text_xs()
                            .text_color(muted)
                            .child(item.category),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(item.label),
                    )
                    .when(!item.shortcut.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .font_family(mono.clone())
                                .text_color(muted)
                                .child(item.shortcut),
                        )
                    })
            })
            .collect();

        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::black().opacity(0.35))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(72.))
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_palette(&ClosePalette, window, cx)),
            )
            .child(
                v_flex()
                    .id("palette-modal")
                    .w(px(540.))
                    .max_h(px(420.))
                    .rounded_lg()
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .key_context("Palette")
                    .on_action(cx.listener(Self::close_palette))
                    .on_action(cx.listener(Self::palette_prev))
                    .on_action(cx.listener(Self::palette_next))
                    .child(
                        div()
                            .p_2()
                            .border_b_1()
                            .border_color(border)
                            .child(Input::new(&self.palette_input)),
                    )
                    .child(
                        div()
                            .id("palette-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(rows.is_empty(), |list| {
                                list.child(
                                    div()
                                        .p_3()
                                        .text_sm()
                                        .text_color(muted)
                                        .child("No matching commands, tabs, or files."),
                                )
                            })
                            .children(rows),
                    ),
            )
    }

}
