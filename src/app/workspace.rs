use super::*;

impl Studio {
    // ---- files -----------------------------------------------------------

    pub(super) fn set_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        // Persist departing project's workspace & REPL history before switching.
        self.persist_workspace();
        // Scripts name their data relative to the project, so the project is
        // the working directory of the session.
        if let Err(error) = std::env::set_current_dir(&root) {
            self.push_line(
                &format!("Cannot use {} as the working directory: {error}", root.display()),
                LineKind::Error,
            );
        }
        self.expanded.clear();
        self.entries = files::list(&root, &self.expanded);
        self.git_status = crate::git_panel::GitStatus::default();
        self.git_selected = None;
        self.git_diff.clear();
        self.term_cwd = root.clone();
        self.history = crate::history::History::load_for_project(Some(&root));
        *self.known_workspace.borrow_mut() = Some(root.clone());
        self.workspace = Some(root);
        self.persist_workspace();
        self.git_refresh(cx);
        cx.notify();
    }

    /// Switch to project folder `root` and restore any saved per-project
    /// layout, Pipe X-Ray setting, open tabs, and REPL history.
    pub(super) fn switch_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let saved = crate::settings::load_project_workspace(&root);
        self.restoring_workspace = true;
        self.set_workspace(root.clone(), cx);
        if let Some(state) = saved {
            self.layout = LayoutMode::from_word(&state.layout);
            self.trace_pipes = state.trace_pipes;
            for tab in &state.open_tabs {
                if tab.path.is_file() {
                    self.open_path(&tab.path, tab.as_text, window, cx);
                }
            }
            if let Some(active_path) = state.active_tab {
                if let Some(index) = self
                    .docs
                    .iter()
                    .position(|doc| doc.path.as_deref() == Some(active_path.as_path()))
                {
                    self.activate(index, cx);
                }
            }
        }
        self.restoring_workspace = false;
        self.persist_workspace();
        self.status = format!("Opened project {}", file_name(&root)).into();
        cx.notify();
    }

    pub(super) fn refresh_entries(&mut self, cx: &mut Context<Self>) {
        if let Some(root) = &self.workspace {
            self.entries = files::list(root, &self.expanded);
        }
        self.git_refresh(cx);
    }

    pub(super) fn find_in_files(&mut self, _: &FindInFiles, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout != LayoutMode::Workbench {
            self.layout = LayoutMode::Workbench;
        }
        self.sidebar = SidebarTab::Search;
        crate::settings::save_sidebar(self.sidebar.word());
        self.search_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(super) fn run_workspace_search(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace.clone() else {
            self.status = "Open a folder before searching workspace files".into();
            cx.notify();
            return;
        };
        let query = self.search_input.read(cx).value().to_string();
        if query.trim().is_empty() {
            self.search_gen += 1;
            self.search_results = crate::search::SearchResults::default();
            self.status = "Ready".into();
            cx.notify();
            return;
        }
        self.search_gen += 1;
        let gen = self.search_gen;
        let case_sensitive = self.search_case;
        self.status = format!("Searching for \"{}\"…", query.trim()).into();
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { crate::search::find_in_files(&root, &query, case_sensitive) });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.search_gen != gen {
                    return;
                }
                this.status = format!(
                    "{} matches across {} files",
                    results.matches.len(),
                    results.files_searched
                )
                .into();
                this.search_results = results;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_search_match(
        &mut self,
        hit: &crate::search::SearchMatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(&hit.path, true, window, cx);
        if let Some(editor) = self.active_editor() {
            let pos = Position::new(hit.line.saturating_sub(1) as u32, hit.column as u32);
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(pos, window, cx);
                editor.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn set_layout(&mut self, layout: LayoutMode, cx: &mut Context<Self>) {
        self.layout = layout;
        self.persist_workspace();
        self.status = format!("Layout: {}", layout.label()).into();
        cx.notify();
    }

    pub(super) fn run_variable_helper(&mut self, expr: String, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.push_line(&format!("bl> {expr}"), LineKind::Input);
        self.last_run_was_script = false;
        self.start(
            crate::run_history::RunKind::Action,
            expr.clone(),
            expr,
            None,
            true,
            0,
            cx,
        );
    }

    pub(super) fn git_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace.clone() else {
            self.git_gen += 1;
            self.git_status = crate::git_panel::GitStatus::default();
            self.git_diff.clear();
            cx.notify();
            return;
        };
        self.git_gen += 1;
        let gen = self.git_gen;
        let selected = self.git_selected.clone();
        let task = cx.background_executor().spawn(async move {
            let status = crate::git_panel::status(&root);
            let diff = selected
                .as_ref()
                .map(|(path, staged)| crate::git_panel::diff(&root, path, *staged));
            (status, diff)
        });
        cx.spawn(async move |this, cx| {
            let (status, diff) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.git_gen != gen {
                    return;
                }
                this.git_status = status;
                if let Some(diff) = diff {
                    this.git_diff = diff;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn git_select(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        self.git_selected = Some((path.clone(), staged));
        let Some(root) = self.workspace.clone() else {
            self.git_diff.clear();
            cx.notify();
            return;
        };
        self.git_gen += 1;
        let gen = self.git_gen;
        let task = cx
            .background_executor()
            .spawn(async move { crate::git_panel::diff(&root, &path, staged) });
        cx.spawn(async move |this, cx| {
            let diff = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.git_gen != gen {
                    return;
                }
                this.git_diff = diff;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn git_toggle_stage(&mut self, path: &str, currently_staged: bool, cx: &mut Context<Self>) {
        let Some(root) = self.workspace.clone() else {
            return;
        };
        let path = path.to_string();
        let label_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            if currently_staged {
                crate::git_panel::unstage(&root, &path)
            } else {
                crate::git_panel::stage(&root, &path)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.status = format!(
                            "{} {label_path}",
                            if currently_staged { "Unstaged" } else { "Staged" }
                        )
                        .into();
                    }
                    Err(error) => this.status = format!("Git: {error}").into(),
                }
                this.git_refresh(cx);
            });
        })
        .detach();
    }

    pub(super) fn git_stage_all(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace.clone() else {
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { crate::git_panel::stage_all(&root) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.status = "Staged all changes".into(),
                    Err(error) => this.status = format!("Git: {error}").into(),
                }
                this.git_refresh(cx);
            });
        })
        .detach();
    }

    pub(super) fn git_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.workspace.clone() else {
            return;
        };
        let message = self.git_commit_input.read(cx).value().to_string();
        let task = cx
            .background_executor()
            .spawn(async move { crate::git_panel::commit(&root, &message) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) => {
                        this.git_commit_input
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.git_selected = None;
                        this.git_diff.clear();
                        this.status = "Committed changes".into();
                    }
                    Err(error) => {
                        this.report_error(format!("Git commit: {error}"), cx);
                    }
                }
                this.git_refresh(cx);
            });
        })
        .detach();
    }

    pub(super) fn click_entry(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        if entry.is_dir {
            if !self.expanded.remove(&entry.path) {
                self.expanded.insert(entry.path.clone());
            }
            self.refresh_entries(cx);
            cx.notify();
        } else {
            self.open_path(&entry.path, false, window, cx);
        }
    }

    // ---- documents -------------------------------------------------------

    pub(super) fn active_doc(&self) -> Option<&Doc> {
        self.docs.get(self.active)
    }

    pub(super) fn active_editor(&self) -> Option<Entity<EditorState>> {
        self.active_doc()?.editor().cloned()
    }

    pub(super) fn active_path(&self) -> Option<PathBuf> {
        self.active_doc()?.path.clone()
    }

    pub(super) fn doc_index(&self, id: usize) -> Option<usize> {
        self.docs.iter().position(|doc| doc.id == id)
    }

    pub(super) fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = index;
        self.focus_editor = true;
        self.persist_workspace();
        cx.notify();
    }

    pub(super) fn push_doc(&mut self, path: Option<PathBuf>, name: &str, kind: DocKind) {
        self.docs.push(Doc {
            id: self.next_doc,
            path,
            name: name.to_string(),
            kind,
        });
        self.next_doc += 1;
        self.active = self.docs.len() - 1;
        self.focus_editor = true;
    }

    /// Open a new script tab holding `text`.
    pub(super) fn add_script(
        &mut self,
        path: Option<PathBuf>,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only BioLang gets BioLang colouring; a README coloured as code is
        // worse than one left plain.
        let is_biolang = path.as_deref().is_none_or(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("bl"))
        });
        let language = if is_biolang {
            crate::highlight::LANGUAGE
        } else {
            "text"
        };
        let weak_studio = cx.weak_entity();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .default_value(text.to_string());
            editor.set_highlighter_factory(
                std::rc::Rc::new(|language: &str| {
                    (language == crate::highlight::LANGUAGE).then(|| {
                        Box::new(crate::highlight::Highlighter::new())
                            as Box<dyn gpui_kit::component::input::InputHighlighter>
                    })
                }),
                cx,
            );
            if is_biolang {
                let lsp = std::rc::Rc::new(Completions {
                    variables: self.known_variables.clone(),
                    workspace: self.known_workspace.clone(),
                    current_path: path.clone(),
                });
                let weak_studio = weak_studio.clone();
                let editor_lsp = editor.lsp_mut();
                editor_lsp.completion_provider = Some(lsp.clone());
                editor_lsp.hover_provider = Some(lsp.clone());
                editor_lsp.definition_provider = Some(lsp);
                editor_lsp.show_document = Some(std::rc::Rc::new(move |params, window, cx| {
                    let Some(target_path) = uri_to_path(&params.uri) else {
                        return false;
                    };
                    if !target_path.is_file() {
                        return false;
                    }
                    let selection = params.selection;
                    let _ = weak_studio.update(cx, |this, cx| {
                        this.open_path(&target_path, true, window, cx);
                        if let Some(editor) = this.active_editor() {
                            if let Some(sel) = selection {
                                editor.update(cx, |editor, cx| {
                                    editor.set_cursor_position(sel.start, window, cx);
                                    editor.focus(window, cx);
                                });
                            }
                        }
                    });
                    true
                }));
            }
            editor
        });
        if is_biolang {
            Self::refresh_diagnostics(&editor, cx);
        }
        let id = self.next_doc;
        let changes = cx.subscribe_in(
            &editor,
            window,
            move |this, editor, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.mark_dirty(id, cx);
                    if is_biolang {
                        Self::refresh_diagnostics(editor, cx);
                    }
                }
            },
        );
        self.push_doc(
            path,
            name,
            DocKind::Script {
                editor,
                dirty: false,
                _changes: changes,
            },
        );
        cx.notify();
    }

    /// Underline the syntax errors in a script as it stands.
    pub(super) fn refresh_diagnostics(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        editor.update(cx, |editor, cx| {
            let text = editor.text().clone();
            let source = text.to_string();
            let Some(diagnostics) = editor.diagnostics_mut() else {
                return;
            };
            diagnostics.reset(&text);
            for problem in bl_language::diagnose(&source) {
                // Lexer/parser spans are character offsets; convert via the
                // shared char-to-UTF-16 helper so non-ASCII text never panics.
                let range = crate::offsets::position_of_char(&source, problem.start)
                    ..crate::offsets::position_of_char(&source, problem.end);
                diagnostics.push(
                    Diagnostic::new(range, problem.message)
                        .with_severity(DiagnosticSeverity::Error)
                        .with_source("biolang"),
                );
            }
            for warn in crate::editor_lsp::semantic_warnings(&source) {
                let range = crate::offsets::position_of_char(&source, warn.start)
                    ..crate::offsets::position_of_char(&source, warn.end);
                diagnostics.push(
                    Diagnostic::new(range, warn.message)
                        .with_severity(DiagnosticSeverity::Warning)
                        .with_source("biolang"),
                );
            }
            cx.notify();
        });
    }

    pub(super) fn mark_dirty(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(index) = self.doc_index(id) else {
            return;
        };
        match &mut self.docs[index].kind {
            DocKind::Script { dirty, .. } => {
                if !*dirty {
                    *dirty = true;
                    cx.notify();
                }
            }
            DocKind::Notebook(nb) => {
                if !nb.dirty {
                    nb.dirty = true;
                    cx.notify();
                }
            }
            DocKind::Genome(_)
            | DocKind::ApiClient(_)
            | DocKind::Table { .. }
            | DocKind::Image(_) => {}
        }
    }

    /// Open `path` in a tab, or show the tab that already has it. Tabular
    /// formats open in the viewer unless `as_text` asks for the editor.
    pub(super) fn open_path(&mut self, path: &Path, as_text: bool, window: &mut Window, cx: &mut Context<Self>) {
        let format = if as_text { None } else { viewer::Format::of(path) };
        let image = if as_text { None } else { image_format(path) };
        let is_notebook = !as_text && crate::notebook::is_notebook_path(path);
        let in_viewer = format.is_some() || image.is_some() || is_notebook;
        let already = self.docs.iter().position(|doc| {
            doc.path.as_deref() == Some(path) && doc.editor().is_none() == in_viewer
        });
        if let Some(index) = already {
            self.activate(index, cx);
            return;
        }
        let name = file_name(path);

        if is_notebook {
            match std::fs::read_to_string(path) {
                Ok(text) => {
                    self.add_notebook(Some(path.to_path_buf()), &name, &text, window, cx);
                    self.persist_workspace();
                    self.status = format!("Opened notebook {name}").into();
                }
                Err(error) => self.status = format!("Cannot open {name}: {error}").into(),
            }
            cx.notify();
            return;
        }

        if let Some(image) = image {
            let too_large = std::fs::metadata(path)
                .map(|metadata| metadata.len() > MAX_IMAGE_BYTES)
                .unwrap_or(false);
            if too_large {
                self.status = format!("{name} is too large to show").into();
            } else {
                match std::fs::read(path) {
                    Ok(bytes) => {
                        let image = Arc::new(Image::from_bytes(image, bytes));
                        self.push_doc(Some(path.to_path_buf()), &name, DocKind::Image(image));
                        self.persist_workspace();
                        self.status = format!("Viewing {name}").into();
                    }
                    Err(error) => self.status = format!("Cannot open {name}: {error}").into(),
                }
            }
            cx.notify();
            return;
        }

        if let Some(format) = format {
            let path_buf = path.to_path_buf();
            let path_bg = path_buf.clone();
            let name_done = name.clone();
            self.status = format!("Loading {name}…").into();
            cx.notify();
            let task = cx
                .background_executor()
                .spawn(async move { viewer::load(&path_bg, format) });
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    match result {
                        Ok(loaded) => {
                            if let Some(index) = this.docs.iter().position(|doc| {
                                doc.path.as_deref() == Some(path_buf.as_path())
                                    && doc.editor().is_none()
                            }) {
                                this.activate(index, cx);
                                this.status = format!("Viewing {name_done}").into();
                                cx.notify();
                                return;
                            }
                            let pane = Self::table_pane(Arc::new(loaded.view), window, cx);
                            this.push_doc(
                                Some(path_buf),
                                &name_done,
                                DocKind::Table {
                                    format: Some(format),
                                    pane,
                                    offset: loaded.offset,
                                    truncated: loaded.truncated,
                                },
                            );
                            this.persist_workspace();
                            this.status = format!("Viewing {name_done}").into();
                        }
                        Err(error) => {
                            this.report_error(format!("{name_done}: {error}"), cx);
                            return;
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        if !files::is_editable(path) {
            self.status = format!("{name} is not a text file").into();
            cx.notify();
            return;
        }
        let too_large = std::fs::metadata(path)
            .map(|metadata| metadata.len() > files::MAX_EDITOR_BYTES)
            .unwrap_or(false);
        if too_large {
            self.status = format!("{name} is too large to open in the editor").into();
            cx.notify();
            return;
        }
        match std::fs::read_to_string(path) {
            Ok(text) => {
                self.add_script(Some(path.to_path_buf()), &name, &text, window, cx);
                self.persist_workspace();
                self.status = format!("Opened {name}").into();
            }
            Err(error) => {
                self.status = format!("Cannot open {name}: {error}").into();
            }
        }
        cx.notify();
    }

    /// Open an embedded example as an unsaved copy: the one in the binary
    /// cannot be edited, and saving asks where the copy should go.
    pub(super) fn open_example(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(example) = crate::library::examples().get(index) else {
            return;
        };
        if example.name.ends_with(".bln") {
            self.add_notebook(None, &example.name, example.source, window, cx);
        } else {
            self.add_script(None, &example.name, example.source, window, cx);
        }
        self.status = format!("Example {} opened as a copy", example.name).into();
    }

    pub(super) fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_doc().map(|doc| doc.id) {
            self.close_doc(id, false, window, cx);
        }
    }

    /// Close the window, settling tabs with unsaved changes one at a time.
    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.docs.iter().find(|doc| doc.is_dirty()).map(|doc| doc.id) {
            Some(id) => self.close_doc(id, true, window, cx),
            None => window.remove_window(),
        }
    }

    /// Close a tab, asking first if it has unsaved changes. With
    /// `closing_window`, carry on closing the window afterwards.
    pub(super) fn close_doc(
        &mut self,
        id: usize,
        closing_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.doc_index(id) else {
            return;
        };
        if !self.docs[index].is_dirty() {
            self.remove_doc(id, cx);
            if closing_window {
                self.close_window(window, cx);
            }
            return;
        }
        // Show what is being asked about.
        self.activate(index, cx);
        let name = self.docs[index].title();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Save changes to {name}?"),
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let save = match answer.await {
                Ok(0) => true,
                Ok(1) => false,
                // Cancel, or the prompt was dismissed.
                _ => return,
            };
            if save {
                let known = this
                    .update(cx, |this, _| {
                        this.doc_index(id).and_then(|index| this.docs[index].path.clone())
                    })
                    .ok()
                    .flatten();
                let path = match known {
                    Some(path) => path,
                    None => {
                        // Never saved: it needs a name first.
                        let Ok(picked) = this.update(cx, |this, cx| this.prompt_save_path(id, cx))
                        else {
                            return;
                        };
                        match picked.await {
                            Ok(Ok(Some(path))) => path,
                            // No name chosen: keep the text rather than lose it.
                            _ => return,
                        }
                    }
                };
                let saved = this
                    .update(cx, |this, cx| this.write_doc(id, &path, cx))
                    .unwrap_or(false);
                if !saved {
                    // The write failed and said so; do not throw the text away.
                    return;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.remove_doc(id, cx);
                if closing_window {
                    this.close_window(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn remove_doc(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(index) = self.doc_index(id) else {
            return;
        };
        self.docs.remove(index);
        // Keep showing the same tab, or the neighbour of the one that closed.
        if self.active > index || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        // The closed tab may have held focus; hand it to whatever shows now.
        self.focus_editor = true;
        self.persist_workspace();
        cx.notify();
    }

    pub(super) fn prompt_save_path(
        &self,
        id: usize,
        cx: &mut Context<Self>,
    ) -> futures::channel::oneshot::Receiver<gpui_kit::Result<Option<PathBuf>>> {
        let directory = self
            .workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        // An example keeps its name; anything else is a new script.
        let suggested = self
            .doc_index(id)
            .map(|index| {
                let doc = &self.docs[index];
                if matches!(doc.kind, DocKind::Notebook(_)) {
                    if doc.name.ends_with(".bln") || doc.name.ends_with(".bl.md") {
                        doc.name.clone()
                    } else {
                        "untitled.bln".to_string()
                    }
                } else if doc.name.ends_with(".bl") {
                    doc.name.clone()
                } else {
                    "untitled.bl".to_string()
                }
            })
            .unwrap_or_else(|| "untitled.bl".to_string());
        cx.prompt_for_new_path(&directory, Some(&suggested))
    }

    /// Run the statement that reads a viewed file into a session variable.
    pub(super) fn load_into_session(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.running {
            self.status = "A run is in progress; load the file when it finishes".into();
            cx.notify();
            return;
        }
        let Some(doc) = self.doc_index(id).map(|index| &self.docs[index]) else {
            return;
        };
        let (Some(path), DocKind::Table { format: Some(format), .. }) = (&doc.path, &doc.kind) else {
            return;
        };
        let load_label = format!("load {}", file_name(path));
        let code = viewer::load_statement(path, *format, |name| {
            crate::highlight::KEYWORDS.contains(&name)
                || crate::library::builtins()
                    .iter()
                    .any(|builtin| builtin.name == name)
        });
        self.push_line(&format!("bl> {code}"), LineKind::Input);
        self.last_run_was_script = false;
        self.start(
            crate::run_history::RunKind::Action,
            load_label,
            code,
            None,
            true,
            0,
            cx,
        );
    }

    pub(super) fn open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.switch_project(path, window, cx)
                    });
                }
            }
        })
        .detach();
    }

    pub(super) fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.workspace.is_none() {
                            if let Some(parent) = path.parent() {
                                this.set_workspace(parent.to_path_buf(), cx);
                            }
                        }
                        this.open_path(&path, false, window, cx);
                    });
                }
            }
        })
        .detach();
    }

    pub(super) fn save_file(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_doc() else {
            return;
        };
        let id = doc.id;
        if !doc.is_saveable() {
            self.status = "Nothing to save: this tab is a viewer".into();
            cx.notify();
            return;
        }
        if let Some(path) = doc.path.clone() {
            self.write_doc(id, &path, cx);
            return;
        }
        let picked = self.prompt_save_path(id, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = picked.await {
                let _ = this.update(cx, |this, cx| {
                    this.write_doc(id, &path, cx);
                    this.refresh_entries(cx);
                });
            }
        })
        .detach();
    }

    /// Write a script or notebook tab to `path` and make that its file. Returns
    /// whether the write succeeded.
    pub(super) fn write_doc(&mut self, id: usize, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.doc_index(id) else {
            return false;
        };
        let text = match &self.docs[index].kind {
            DocKind::Script { editor, .. } => editor.read(cx).value().to_string(),
            DocKind::Notebook(_) => {
                let Some(nb_doc) = self.nb_collect_doc(id, cx) else {
                    return false;
                };
                crate::notebook::serialize(&nb_doc)
            }
            DocKind::Genome(_)
            | DocKind::ApiClient(_)
            | DocKind::Table { .. }
            | DocKind::Image(_) => return false,
        };
        let saved = match std::fs::write(path, text) {
            Ok(()) => {
                let doc = &mut self.docs[index];
                doc.path = Some(path.to_path_buf());
                match &mut doc.kind {
                    DocKind::Script { dirty, .. } => *dirty = false,
                    DocKind::Notebook(nb) => nb.dirty = false,
                    DocKind::Genome(_)
            | DocKind::ApiClient(_)
            | DocKind::Table { .. }
            | DocKind::Image(_) => {}
                }
                self.persist_workspace();
                self.status = format!("Saved {}", file_name(path)).into();
                true
            }
            Err(error) => {
                self.status = format!("Cannot save {}: {error}", file_name(path)).into();
                false
            }
        };
        cx.notify();
        saved
    }

    pub(super) fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.add_script(None, "untitled", "", window, cx);
        self.status = "New file".into();
    }

    pub(super) fn new_notebook(&mut self, _: &NewNotebook, window: &mut Window, cx: &mut Context<Self>) {
        self.add_notebook(None, "untitled.bln", crate::notebook::STARTER, window, cx);
        self.status = "New notebook".into();
    }

    pub(super) fn format_document(&mut self, _: &FormatDocument, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(id)) = (self.active_editor(), self.active_doc().map(|doc| doc.id))
        else {
            return;
        };
        let source = editor.read(cx).value().to_string();
        // The formatter works on a parsed program. Asking it to format source
        // that does not parse would at best do nothing and at worst rearrange
        // code around the error, so say what is wrong instead.
        if let Some(problem) = crate::session::syntax_error(&source) {
            let first = problem.lines().next().unwrap_or("syntax error").to_string();
            self.status = format!("Not formatted: {first}").into();
            cx.notify();
            return;
        }
        let formatted = bl_fmt::format_source(&source, bl_fmt::FormatOptions::default());
        if formatted == source {
            self.status = "Already formatted".into();
        } else {
            let cursor = editor.read(cx).cursor_position();
            editor.update(cx, |editor, cx| {
                editor.set_value(formatted, window, cx);
                editor.set_cursor_position(cursor, window, cx);
            });
            self.mark_dirty(id, cx);
            self.status = "Formatted".into();
        }
        cx.notify();
    }

    pub(super) fn copy_console(&mut self, _: &CopyConsole, _: &mut Window, cx: &mut Context<Self>) {
        let mut text = String::new();
        for line in &self.console {
            text.push_str(line.text.trim_end());
            text.push('\n');
        }
        text.push_str(&self.console_partial);
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.status = "Console output copied".into();
        cx.notify();
    }

    pub(super) fn clear_console(&mut self, _: &ClearConsole, _: &mut Window, cx: &mut Context<Self>) {
        self.console_dropped += self.console.len() as u64;
        self.console.clear();
        self.console_partial.clear();
        cx.notify();
    }

    pub(super) fn set_theme(mode: Option<ThemeMode>, window: &mut Window, cx: &mut Context<Self>) {
        match mode {
            Some(mode) => Theme::change(mode, Some(window), cx),
            None => Theme::sync_system_appearance(Some(window), cx),
        }
        crate::settings::save_theme(mode);
        cx.refresh_windows();
    }

}
