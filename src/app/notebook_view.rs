use super::*;

impl Studio {
    // ---- notebooks -------------------------------------------------------

    pub(super) fn build_nb_cell(
        &self,
        doc_id: usize,
        cell_id: usize,
        source: crate::notebook::CellSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NbCell {
        let is_code = source.kind == crate::notebook::CellKind::Code;
        let language = if is_code {
            crate::highlight::LANGUAGE
        } else {
            "text"
        };
        let start_editing = !is_code && source.source.trim().is_empty();
        let weak_studio = cx.weak_entity();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .default_value(source.source.clone());
            editor.set_highlighter_factory(
                std::rc::Rc::new(|language: &str| {
                    (language == crate::highlight::LANGUAGE).then(|| {
                        Box::new(crate::highlight::Highlighter::new())
                            as Box<dyn gpui_kit::component::input::InputHighlighter>
                    })
                }),
                cx,
            );
            if is_code {
                let lsp = std::rc::Rc::new(Completions {
                    variables: self.known_variables.clone(),
                    workspace: self.known_workspace.clone(),
                    current_path: None,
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
        if is_code {
            Self::refresh_diagnostics(&editor, cx);
        }
        let changes = cx.subscribe_in(
            &editor,
            window,
            move |this, editor, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.mark_dirty(doc_id, cx);
                    if is_code {
                        Self::refresh_diagnostics(editor, cx);
                    }
                    cx.notify();
                }
            },
        );
        NbCell {
            id: cell_id,
            kind: source.kind,
            editor,
            editing: start_editing,
            output: Vec::new(),
            partial: String::new(),
            results: Vec::new(),
            pending: Vec::new(),
            exec_count: None,
            elapsed: None,
            failed: false,
            _changes: changes,
        }
    }

    pub(super) fn add_notebook(
        &mut self,
        path: Option<PathBuf>,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parsed = crate::notebook::parse(text);
        let doc_id = self.next_doc;
        let mut cells = Vec::with_capacity(parsed.cells.len());
        let mut next_cell_id = 0usize;
        for cell_src in parsed.cells {
            let cell = self.build_nb_cell(doc_id, next_cell_id, cell_src, window, cx);
            cells.push(cell);
            next_cell_id += 1;
        }
        let selected = cells
            .iter()
            .position(|c| c.kind == crate::notebook::CellKind::Code)
            .unwrap_or(0);
        self.push_doc(
            path,
            name,
            DocKind::Notebook(NotebookState {
                front_matter: parsed.front_matter,
                cells,
                selected,
                next_cell_id,
                dirty: false,
            }),
        );
        cx.notify();
    }

    pub(super) fn nb_cell_mut(&mut self, doc_id: usize, cell_id: usize) -> Option<&mut NbCell> {
        let idx = self.doc_index(doc_id)?;
        let DocKind::Notebook(nb) = &mut self.docs[idx].kind else {
            return None;
        };
        nb.cells.iter_mut().find(|c| c.id == cell_id)
    }

    pub(super) fn nb_cell_hides_output(&self, doc_id: usize, cell_id: usize, cx: &App) -> bool {
        let Some(idx) = self.doc_index(doc_id) else {
            return false;
        };
        let DocKind::Notebook(nb) = &self.docs[idx].kind else {
            return false;
        };
        let Some(cell) = nb.cells.iter().find(|c| c.id == cell_id) else {
            return false;
        };
        let src = crate::notebook::CellSource::code(cell.editor.read(cx).value().to_string());
        src.directives().hide_output
    }

    pub(super) fn nb_collect_doc(&self, doc_id: usize, cx: &App) -> Option<crate::notebook::NotebookDoc> {
        let idx = self.doc_index(doc_id)?;
        let DocKind::Notebook(nb) = &self.docs[idx].kind else {
            return None;
        };
        let cells = nb
            .cells
            .iter()
            .map(|c| crate::notebook::CellSource {
                kind: c.kind,
                source: c.editor.read(cx).value().to_string(),
            })
            .collect();
        Some(crate::notebook::NotebookDoc {
            front_matter: nb.front_matter.clone(),
            cells,
        })
    }

    pub(super) fn run_notebook_cell(&mut self, doc_id: usize, cell_id: usize, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.cell_queue.clear();
        self.launch_notebook_cell(doc_id, cell_id, cx);
    }

    pub(super) fn run_all_notebook_cells(&mut self, doc_id: usize, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let DocKind::Notebook(nb) = &self.docs[idx].kind else {
            return;
        };
        let ids: Vec<usize> = nb
            .cells
            .iter()
            .filter(|c| c.kind == crate::notebook::CellKind::Code)
            .filter(|c| {
                let src = crate::notebook::CellSource::code(c.editor.read(cx).value().to_string());
                !src.directives().skip && !src.source.trim().is_empty()
            })
            .map(|c| c.id)
            .collect();
        if ids.is_empty() {
            self.status = "No runnable code cells in this notebook".into();
            cx.notify();
            return;
        }
        self.cell_queue.clear();
        for cell_id in &ids[1..] {
            self.cell_queue.push_back((doc_id, *cell_id));
        }
        self.launch_notebook_cell(doc_id, ids[0], cx);
    }

    pub(super) fn launch_notebook_cell(&mut self, doc_id: usize, cell_id: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let file = self.docs[idx].path.clone();
        let source = {
            let DocKind::Notebook(nb) = &self.docs[idx].kind else {
                return;
            };
            let Some(cell) = nb.cells.iter().find(|c| c.id == cell_id) else {
                return;
            };
            cell.editor.read(cx).value().to_string()
        };
        let parsed = crate::notebook::CellSource::code(source.clone());
        let directives = parsed.directives();
        if directives.skip {
            if let Some(cell) = self.nb_cell_mut(doc_id, cell_id) {
                cell.output.clear();
                cell.results.clear();
                cell.elapsed = Some("skipped".to_string());
                cell.failed = false;
            }
            if let Some((next_doc, next_cell)) = self.cell_queue.pop_front() {
                self.launch_notebook_cell(next_doc, next_cell, cx);
            }
            cx.notify();
            return;
        }
        if source.trim().is_empty() {
            if let Some((next_doc, next_cell)) = self.cell_queue.pop_front() {
                self.launch_notebook_cell(next_doc, next_cell, cx);
            }
            return;
        }

        let exec_n = self.next_exec_count;
        self.next_exec_count += 1;
        if let Some(cell) = self.nb_cell_mut(doc_id, cell_id) {
            cell.output.clear();
            cell.partial.clear();
            cell.results.clear();
            cell.pending.clear();
            cell.exec_count = Some(exec_n);
            cell.elapsed = None;
            cell.failed = false;
            if directives.echo {
                for line in source.lines() {
                    cell.output.push(ConsoleLine {
                        text: format!("> {line}").into(),
                        kind: LineKind::Input,
                    });
                }
            }
        }
        self.push_line(&format!("── cell [{exec_n}]"), LineKind::Note);
        self.active_cell = Some((doc_id, cell_id));
        self.last_run_was_script = false;
        self.start(
            crate::run_history::RunKind::Cell,
            format!("cell [{exec_n}]"),
            source,
            file,
            true,
            0,
            cx,
        );
    }

    pub(super) fn nb_insert_cell(
        &mut self,
        doc_id: usize,
        at_index: usize,
        kind: crate::notebook::CellKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let next_cell_id = match &self.docs[idx].kind {
            DocKind::Notebook(nb) => nb.next_cell_id,
            _ => return,
        };
        let src = crate::notebook::CellSource {
            kind,
            source: String::new(),
        };
        let mut cell = self.build_nb_cell(doc_id, next_cell_id, src, window, cx);
        if kind == crate::notebook::CellKind::Markdown {
            cell.editing = true;
        }
        let editor = cell.editor.clone();
        if let DocKind::Notebook(nb) = &mut self.docs[idx].kind {
            let pos = at_index.min(nb.cells.len());
            nb.cells.insert(pos, cell);
            nb.next_cell_id += 1;
            nb.selected = pos;
            nb.dirty = true;
        }
        editor.update(cx, |ed, cx| ed.focus(window, cx));
        cx.notify();
    }

    pub(super) fn nb_delete_cell(&mut self, doc_id: usize, cell_id: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        if let DocKind::Notebook(nb) = &mut self.docs[idx].kind {
            if nb.cells.len() <= 1 {
                return;
            }
            if let Some(pos) = nb.cells.iter().position(|c| c.id == cell_id) {
                nb.cells.remove(pos);
                nb.selected = nb.selected.min(nb.cells.len().saturating_sub(1));
                nb.dirty = true;
                cx.notify();
            }
        }
    }

    pub(super) fn nb_move_cell(&mut self, doc_id: usize, cell_id: usize, delta: isize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        if let DocKind::Notebook(nb) = &mut self.docs[idx].kind {
            let Some(pos) = nb.cells.iter().position(|c| c.id == cell_id) else {
                return;
            };
            let target = (pos as isize + delta).clamp(0, (nb.cells.len() - 1) as isize) as usize;
            if target != pos {
                let cell = nb.cells.remove(pos);
                nb.cells.insert(target, cell);
                nb.selected = target;
                nb.dirty = true;
                cx.notify();
            }
        }
    }

    pub(super) fn nb_clear_outputs(&mut self, doc_id: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        if let DocKind::Notebook(nb) = &mut self.docs[idx].kind {
            for cell in &mut nb.cells {
                cell.output.clear();
                cell.partial.clear();
                cell.results.clear();
                cell.pending.clear();
                cell.exec_count = None;
                cell.elapsed = None;
                cell.failed = false;
            }
            cx.notify();
        }
    }

    pub(super) fn nb_export_script(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(nb_doc) = self.nb_collect_doc(doc_id, cx) else {
            return;
        };
        let script = crate::notebook::export_script(&nb_doc);
        let base = self
            .doc_index(doc_id)
            .map(|i| self.docs[i].title())
            .unwrap_or_else(|| "notebook".to_string());
        let stem = base
            .strip_suffix(".bl.md")
            .or_else(|| base.strip_suffix(".bln"))
            .unwrap_or(&base);
        self.add_script(None, &format!("{stem}.bl"), &script, window, cx);
        self.status = format!("Exported {stem}.bl").into();
    }

    pub(super) fn render_notebook(
        &self,
        doc_id: usize,
        path: Option<PathBuf>,
        nb: &NotebookState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let danger = theme.danger;
        let warning = theme.warning;
        let fg = theme.foreground;
        let muted_bg = theme.muted;
        let title_bg = theme.title_bar;
        let mono = theme.mono_font_family.clone();

        let total_cells = nb.cells.len();
        let running = self.running;
        let active_cell = self.active_cell;

        let cell_cards: Vec<_> = nb
            .cells
            .iter()
            .enumerate()
            .map(|(cell_index, cell)| {
                let cell_id = cell.id;
                let is_selected = cell_index == nb.selected;
                let is_running = active_cell == Some((doc_id, cell_id));
                let is_code = cell.kind == crate::notebook::CellKind::Code;
                let source_text = cell.editor.read(cx).value().to_string();
                let line_count = source_text.lines().count().max(1);
                let directives = if is_code {
                    crate::notebook::CellSource::code(source_text.clone()).directives()
                } else {
                    crate::notebook::Directives::default()
                };
                let badges = directives.badges();

                let card_border = if cell.failed {
                    danger
                } else if is_selected {
                    primary
                } else {
                    border
                };

                let status_label = if is_code {
                    let exec = cell
                        .exec_count
                        .map(|n| format!("[{n}]"))
                        .unwrap_or_else(|| "[ ]".to_string());
                    if is_running {
                        format!("Code {exec} · running…")
                    } else if let Some(elapsed) = &cell.elapsed {
                        format!("Code {exec} · {elapsed}")
                    } else {
                        format!("Code {exec}")
                    }
                } else {
                    "Markdown".to_string()
                };

                let editor_height = if is_code {
                    (line_count.clamp(2, 24) as f32) * 20. + 22.
                } else {
                    (line_count.clamp(3, 18) as f32) * 20. + 22.
                };

                let body_el = if is_code || cell.editing {
                    div()
                        .h(px(editor_height))
                        .w_full()
                        .child(Editor::new(&cell.editor).h_full().bordered(false))
                        .into_any_element()
                } else {
                    render_markdown_preview(&source_text, muted, border, muted_bg, mono.clone())
                        .into_any_element()
                };

                let has_output = !cell.output.is_empty() || !cell.results.is_empty();
                let output_lines: Vec<_> = cell
                    .output
                    .iter()
                    .map(|line| {
                        let color = match line.kind {
                            LineKind::Output => fg,
                            LineKind::Input => primary,
                            LineKind::Warning => warning,
                            LineKind::Error => danger,
                            LineKind::Note => muted,
                        };
                        div().text_color(color).child(line.text.clone())
                    })
                    .collect();

                let result_els: Vec<_> = cell
                    .results
                    .iter()
                    .map(|shown| match shown {
                        Shown::Table(pane) => {
                            let rows = pane.view.rows.len();
                            let h = ((rows.min(8) as f32) * 28. + 36.).clamp(80., 240.);
                            div()
                                .h(px(h))
                                .w_full()
                                .border_t_1()
                                .border_color(border)
                                .child(DataTable::new(&pane.state).stripe(true))
                                .into_any_element()
                        }
                        Shown::Plot { image, .. } => div()
                            .h(px(280.))
                            .w_full()
                            .border_t_1()
                            .border_color(border)
                            .child(picture(image, 8.))
                            .into_any_element(),
                    })
                    .collect();

                v_flex()
                    .id(("nb-cell", doc_id * 10_000 + cell_id))
                    .rounded_md()
                    .border_1()
                    .border_color(card_border)
                    .overflow_hidden()
                    .on_mouse_down(
                        gpui_kit::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(idx) = this.doc_index(doc_id) {
                                if let DocKind::Notebook(nb) = &mut this.docs[idx].kind {
                                    if nb.selected != cell_index {
                                        nb.selected = cell_index;
                                        cx.notify();
                                    }
                                }
                            }
                        }),
                    )
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .gap_1()
                            .items_center()
                            .bg(title_bg)
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono.clone())
                                    .text_color(if cell.failed { danger } else { muted })
                                    .child(status_label),
                            )
                            .children(badges.into_iter().map(|badge| {
                                div()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(muted_bg)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(badge)
                            }))
                            .child(div().flex_1())
                            .when(is_code, |bar| {
                                bar.child(
                                    Button::new(("nb-run", doc_id * 10_000 + cell_id))
                                        .small()
                                        .ghost()
                                        .label(if is_running { "Running…" } else { "▶ Run" })
                                        .disabled(running)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.run_notebook_cell(doc_id, cell_id, cx)
                                        })),
                                )
                            })
                            .when(!is_code, |bar| {
                                let editing = cell.editing;
                                bar.child(
                                    Button::new(("nb-edit-md", doc_id * 10_000 + cell_id))
                                        .small()
                                        .ghost()
                                        .label(if editing { "Preview" } else { "Edit" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(c) = this.nb_cell_mut(doc_id, cell_id) {
                                                c.editing = !c.editing;
                                                cx.notify();
                                            }
                                        })),
                                )
                            })
                            .when(cell_index > 0, |bar| {
                                bar.child(
                                    Button::new(("nb-up", doc_id * 10_000 + cell_id))
                                        .small()
                                        .ghost()
                                        .label("↑")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.nb_move_cell(doc_id, cell_id, -1, cx)
                                        })),
                                )
                            })
                            .when(cell_index + 1 < total_cells, |bar| {
                                bar.child(
                                    Button::new(("nb-down", doc_id * 10_000 + cell_id))
                                        .small()
                                        .ghost()
                                        .label("↓")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.nb_move_cell(doc_id, cell_id, 1, cx)
                                        })),
                                )
                            })
                            .child(
                                Button::new(("nb-add-below", doc_id * 10_000 + cell_id))
                                    .small()
                                    .ghost()
                                    .label("+")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.nb_insert_cell(
                                            doc_id,
                                            cell_index + 1,
                                            crate::notebook::CellKind::Code,
                                            window,
                                            cx,
                                        )
                                    })),
                            )
                            .when(total_cells > 1, |bar| {
                                bar.child(
                                    Button::new(("nb-del", doc_id * 10_000 + cell_id))
                                        .small()
                                        .ghost()
                                        .label("×")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.nb_delete_cell(doc_id, cell_id, cx)
                                        })),
                                )
                            }),
                    )
                    .child(body_el)
                    .when(has_output, |card| {
                        card.child(
                            v_flex()
                                .border_t_1()
                                .border_color(border)
                                .bg(muted_bg.opacity(0.35))
                                .when(!output_lines.is_empty(), |box_el| {
                                    box_el.child(
                                        v_flex()
                                            .px_3()
                                            .py_2()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .children(output_lines),
                                    )
                                })
                                .children(result_els),
                        )
                    })
            })
            .collect();

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Button::new(("nb-run-all", doc_id))
                            .small()
                            .primary()
                            .label("Run All  F5")
                            .disabled(running)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_all_notebook_cells(doc_id, cx)
                            })),
                    )
                    .child(
                        Button::new(("nb-add-code", doc_id))
                            .small()
                            .ghost()
                            .label("+ Code")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.nb_insert_cell(
                                    doc_id,
                                    total_cells,
                                    crate::notebook::CellKind::Code,
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new(("nb-add-md", doc_id))
                            .small()
                            .ghost()
                            .label("+ Markdown")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.nb_insert_cell(
                                    doc_id,
                                    total_cells,
                                    crate::notebook::CellKind::Markdown,
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        Button::new(("nb-clear", doc_id))
                            .small()
                            .ghost()
                            .label("Clear Outputs")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.nb_clear_outputs(doc_id, cx)
                            })),
                    )
                    .child(
                        Button::new(("nb-export-bl", doc_id))
                            .small()
                            .ghost()
                            .label("Export .bl")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.nb_export_script(doc_id, window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .when_some(path, |bar, path| {
                        bar.child(
                            Button::new(("nb-as-text", doc_id))
                                .small()
                                .ghost()
                                .label("Open as Text")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_path(&path, true, window, cx)
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .id(("nb-scroll", doc_id))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(v_flex().p_4().gap_3().children(cell_cards)),
            )
    }

}

/// Lightweight native Markdown preview for notebook prose cells (headings,
/// blockquotes, bullet lists, non-BioLang fenced blocks, and paragraphs).
pub(super) fn render_markdown_preview(
    text: &str,
    muted: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    muted_bg: gpui_kit::Hsla,
    mono: SharedString,
) -> impl IntoElement {
    let mut blocks: Vec<gpui_kit::AnyElement> = Vec::new();
    let mut in_fence = false;
    let mut fence_lines: Vec<String> = Vec::new();

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_fence {
                blocks.push(
                    div()
                        .p_2()
                        .rounded_sm()
                        .bg(muted_bg)
                        .font_family(mono.clone())
                        .text_xs()
                        .child(fence_lines.join("\n"))
                        .into_any_element(),
                );
                fence_lines.clear();
                in_fence = false;
            } else {
                in_fence = true;
            }
            continue;
        }
        if in_fence {
            fence_lines.push(line.to_string());
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("### ") {
            blocks.push(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(heading.to_string())
                    .into_any_element(),
            );
        } else if let Some(heading) = trimmed.strip_prefix("## ") {
            blocks.push(
                div()
                    .text_base()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(heading.to_string())
                    .into_any_element(),
            );
        } else if let Some(heading) = trimmed.strip_prefix("# ") {
            blocks.push(
                div()
                    .text_lg()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child(heading.to_string())
                    .into_any_element(),
            );
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            blocks.push(
                div()
                    .pl_3()
                    .border_l_2()
                    .border_color(border)
                    .text_sm()
                    .text_color(muted)
                    .child(quote.to_string())
                    .into_any_element(),
            );
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            blocks.push(
                div()
                    .pl_3()
                    .text_sm()
                    .child(format!("• {item}"))
                    .into_any_element(),
            );
        } else {
            blocks.push(div().text_sm().child(trimmed.to_string()).into_any_element());
        }
    }

    v_flex().px_3().py_2().gap_1p5().children(blocks)
}

