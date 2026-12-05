use super::*;

impl Studio {
    // ---- results ---------------------------------------------------------

    pub(super) fn table_pane(view: Arc<TableView>, window: &mut Window, cx: &mut Context<Self>) -> TablePane {
        let grid = Grid::new(view.clone());
        let state = cx.new(|cx| TableState::new(grid, window, cx));
        let filter = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter (e.g. chrom=chr17 padj<0.05)")
        });
        let grid_state = state.clone();
        let changes = cx.subscribe_in(
            &filter,
            window,
            move |_, filter, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = filter.read(cx).value().to_string();
                    grid_state.update(cx, |state, cx| {
                        state.delegate_mut().set_filter(&text);
                        state.refresh(cx);
                    });
                    cx.notify();
                }
            },
        );
        TablePane {
            view,
            state,
            filter,
            _changes: changes,
        }
    }

    /// Show a result table full-width in a centre tab of its own, sharing the
    /// underlying `TableView` data without copying it.
    pub(super) fn open_table_in_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Shown::Table(existing)) = self.results.get(index) else {
            return;
        };
        let view = existing.view.clone();
        let pane = Self::table_pane(view, window, cx);
        self.push_doc(
            None,
            &format!("Table {}", index + 1),
            DocKind::Table {
                format: None,
                pane,
                offset: 0,
                truncated: false,
            },
        );
        cx.notify();
    }

    /// Export the currently filtered & sorted rows of a table grid to CSV/TSV.
    pub(super) fn export_table_grid(
        &mut self,
        state: Entity<TableState<Grid>>,
        suggested_name: &str,
        cx: &mut Context<Self>,
    ) {
        let (view, order) = {
            let grid = state.read(cx).delegate();
            (grid.view.clone(), grid.order.clone())
        };
        let directory = self
            .workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let picked = cx.prompt_for_new_path(&directory, Some(suggested_name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let path_bg = path.clone();
            let row_count = order.len();
            let result = cx
                .background_executor()
                .spawn(async move { crate::table::export_delimited(&view, &order, &path_bg) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(()) => format!(
                        "Exported {} rows to {}",
                        group_thousands(row_count),
                        file_name(&path)
                    ),
                    Err(error) => format!("Cannot export {}: {error}", file_name(&path)),
                }
                .into();
                this.refresh_entries(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Load a different page of a large viewed file without closing the tab.
    pub(super) fn load_table_page(
        &mut self,
        id: usize,
        new_offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.doc_index(id) else {
            return;
        };
        let (Some(path), DocKind::Table {
            format: Some(format),
            pane,
            ..
        }) = (&self.docs[index].path, &self.docs[index].kind)
        else {
            return;
        };
        let path = path.clone();
        let format = *format;
        let keep_stats = pane.state.read(cx).delegate().show_stats;
        let name = file_name(&path);
        self.status = format!("Loading page of {name}…").into();
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { viewer::load_page(&path, format, new_offset, viewer::MAX_ROWS) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(index) = this.doc_index(id) else {
                    return;
                };
                match result {
                    Ok(loaded) => {
                        let pane = Self::table_pane(Arc::new(loaded.view), window, cx);
                        if keep_stats {
                            pane.state
                                .update(cx, |state, _| state.delegate_mut().toggle_stats());
                        }
                        this.docs[index].kind = DocKind::Table {
                            format: Some(format),
                            pane,
                            offset: loaded.offset,
                            truncated: loaded.truncated,
                        };
                        this.status = format!("Viewing {name}").into();
                    }
                    Err(error) => {
                        this.report_error(format!("{name}: {error}"), cx);
                        return;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Show a session variable: evaluate its name, as typing it would.
    pub(super) fn view_variable(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.push_line(&format!("bl> {name}"), LineKind::Input);
        self.last_run_was_script = false;
        self.start(
            crate::run_history::RunKind::Action,
            format!("inspect {name}"),
            name.to_string(),
            None,
            true,
            0,
            cx,
        );
    }

    pub(super) fn clear_results(&mut self, _: &ClearResults, _: &mut Window, cx: &mut Context<Self>) {
        self.results.clear();
        self.pending.clear();
        self.selected_result = 0;
        cx.notify();
    }

    /// Show a plot at the size of the centre area, in a tab of its own.
    pub(super) fn open_plot_in_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Shown::Plot { image, .. }) = self.results.get(index) else {
            return;
        };
        let image = image.clone();
        self.push_doc(None, &format!("Plot {}", index + 1), DocKind::Image(image));
        cx.notify();
    }

    /// Copy a plot to the system clipboard as a PNG image (at the chosen
    /// export scale) or as raw SVG markup.
    pub(super) fn copy_plot(&mut self, index: usize, kind: PlotFile, cx: &mut Context<Self>) {
        let Some(Shown::Plot { svg, .. }) = self.results.get(index) else {
            return;
        };
        match kind {
            PlotFile::Svg => {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(svg.to_string()));
                self.status = "Plot SVG copied to clipboard".into();
            }
            PlotFile::Png => {
                let scale = self.png_preset.scale();
                match crate::plot_export::png(svg, scale) {
                    Ok(bytes) => {
                        let image = Image::from_bytes(ImageFormat::Png, bytes);
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image));
                        self.status = format!(
                            "Plot PNG ({}) copied to clipboard",
                            self.png_preset.label()
                        )
                        .into();
                    }
                    Err(error) => self.status = format!("Cannot copy PNG: {error}").into(),
                }
            }
        }
        cx.notify();
    }

    pub(super) fn cycle_png_preset(&mut self, cx: &mut Context<Self>) {
        self.png_preset = self.png_preset.next();
        self.status = format!("PNG export scale: {}", self.png_preset.label()).into();
        cx.notify();
    }

    /// Ask where to save a plot, then write it there.
    pub(super) fn save_plot(&mut self, index: usize, kind: PlotFile, cx: &mut Context<Self>) {
        let Some(Shown::Plot { svg, .. }) = self.results.get(index) else {
            return;
        };
        let svg = svg.clone();
        let scale = self.png_preset.scale();
        let directory = self
            .workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let suggested = match kind {
            PlotFile::Svg => "plot.svg",
            PlotFile::Png => "plot.png",
        };
        let picked = cx.prompt_for_new_path(&directory, Some(suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = match kind {
                PlotFile::Svg => std::fs::write(&path, svg.as_bytes()).map_err(|e| e.to_string()),
                PlotFile::Png => {
                    crate::plot_export::png(&svg, scale).and_then(|bytes| {
                        std::fs::write(&path, bytes).map_err(|error| error.to_string())
                    })
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.status = match written {
                    Ok(()) => format!("Saved {}", file_name(&path)),
                    Err(error) => format!("Cannot save {}: {error}", file_name(&path)),
                }
                .into();
                this.refresh_entries(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn adopt_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for view in std::mem::take(&mut self.pending) {
            let shown = match view {
                ResultView::Table(view) => Shown::Table(Self::table_pane(view, window, cx)),
                ResultView::Plot(svg) => Shown::Plot {
                    image: Arc::new(Image::from_bytes(
                        ImageFormat::Svg,
                        svg.as_bytes().to_vec(),
                    )),
                    svg,
                },
            };
            self.results.push(shown);
            if self.results.len() > MAX_RESULTS {
                let excess = self.results.len() - MAX_RESULTS;
                self.results.drain(..excess);
            }
            // The newest result is the one just asked for.
            self.selected_result = self.results.len() - 1;
        }
        for doc in &mut self.docs {
            match &mut doc.kind {
                DocKind::Notebook(nb) => {
                    for cell in &mut nb.cells {
                        for view in std::mem::take(&mut cell.pending) {
                            let shown = match view {
                                ResultView::Table(view) => {
                                    Shown::Table(Self::table_pane(view, window, cx))
                                }
                                ResultView::Plot(svg) => Shown::Plot {
                                    image: Arc::new(Image::from_bytes(
                                        ImageFormat::Svg,
                                        svg.as_bytes().to_vec(),
                                    )),
                                    svg,
                                },
                            };
                            cell.results.push(shown);
                        }
                    }
                }
                DocKind::ApiClient(api) => {
                    if let Some(resp) = &mut api.response {
                        if let Some(view) = resp.pending_table.take() {
                            resp.table = Some(Self::table_pane(view, window, cx));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn render_documents(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let tabs = self.docs.iter().enumerate().map(|(index, doc)| {
            let id = doc.id;
            let is_active = index == self.active;
            let title = if doc.is_dirty() {
                format!("{} •", doc.title())
            } else {
                doc.title()
            };
            h_flex()
                .id(("doc", id))
                .h_full()
                .flex_none()
                .pl_3()
                .pr_1()
                .gap_1()
                .items_center()
                .text_sm()
                .border_r_1()
                .border_color(cx.theme().border)
                .cursor_pointer()
                .when(is_active, |tab| tab.bg(cx.theme().background))
                .when(!is_active, |tab| tab.text_color(muted))
                .child(title)
                .child(
                    div()
                        .id(("close-doc", id))
                        .px_1p5()
                        .rounded_sm()
                        .text_color(muted)
                        .hover(|close| close.bg(cx.theme().list_hover))
                        .child("×")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // The tab under the button must not also take the click.
                            cx.stop_propagation();
                            this.close_doc(id, false, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(index) = this.doc_index(id) {
                        this.activate(index, cx);
                    }
                }))
        })
        .collect::<Vec<_>>();

        let body = match self.active_doc() {
            None => div()
                .size_full()
                .p_4()
                .text_sm()
                .text_color(muted)
                .child("Nothing is open. Ctrl+N starts a script; Ctrl+O opens a file.")
                .into_any_element(),
            Some(doc) => match &doc.kind {
                DocKind::Script { editor, dirty, .. } => {
                    let is_dirty = *dirty;
                    let running = self.running;
                    let is_bl = doc.path.as_deref().is_none_or(|p| {
                        p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("bl"))
                    });
                    v_flex()
                        .size_full()
                        .child(
                            h_flex()
                                .px_3()
                                .py_1()
                                .gap_1()
                                .items_center()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(if running {
                                    Button::new("editor-stop")
                                        .small()
                                        .danger()
                                        .label("■ Stop  Shift+F5")
                                        .tooltip("Stop running script (Shift+F5)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.stop_run(&StopRun, window, cx)
                                        }))
                                } else {
                                    Button::new("editor-run")
                                        .small()
                                        .primary()
                                        .label("▶ Run  F5")
                                        .tooltip("Run entire script in the active BioLang session (F5)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_script(&RunScript, window, cx)
                                        }))
                                })
                                .child(
                                    Button::new("editor-step")
                                        .small()
                                        .ghost()
                                        .label(format!("▶ Step  {}", primary_shortcut("Enter")))
                                        .tooltip(format!(
                                            "Run selection or current statement and advance ({})",
                                            primary_shortcut("Enter")
                                        ))
                                        .disabled(running)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_selection(&RunSelection, window, cx)
                                        })),
                                )
                                .child(div().flex_1())
                                .when(is_bl, |bar| {
                                    bar.child(
                                        Button::new("editor-format")
                                            .small()
                                            .ghost()
                                            .label("Format")
                                            .tooltip("Format BioLang script (Shift+Alt+F)")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.format_document(&FormatDocument, window, cx)
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("editor-save")
                                        .small()
                                        .ghost()
                                        .label(if is_dirty { "Save •" } else { "Save" })
                                        .tooltip(format!("Save file ({})", primary_shortcut("S")))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_file(&SaveFile, window, cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .child(Editor::new(editor).h_full().bordered(false)),
                        )
                        .into_any_element()
                }
                DocKind::Notebook(nb) => self
                    .render_notebook(doc.id, doc.path.clone(), nb, cx)
                    .into_any_element(),
                DocKind::Genome(genome) => self
                    .render_genome_browser(doc.id, genome, cx)
                    .into_any_element(),
                DocKind::ApiClient(api) => self
                    .render_api_client(doc.id, api, cx)
                    .into_any_element(),
                DocKind::Image(image) => picture(image, 16.).into_any_element(),
                DocKind::Table {
                    format,
                    pane,
                    offset,
                    truncated,
                } => {
                    let (shown, show_stats, stats) = {
                        let grid = pane.state.read(cx).delegate();
                        (grid.shown(), grid.show_stats, grid.stats.clone())
                    };
                    let id = doc.id;
                    let offset = *offset;
                    let truncated = *truncated;
                    let paged = format.is_some() && (offset > 0 || truncated);
                    let path = doc.path.clone();
                    let state_for_stats = pane.state.clone();
                    let filter_for_stats = pane.filter.clone();
                    let caption = match format {
                        Some(format) => {
                            viewer_caption(*format, &pane.view, offset, shown, truncated)
                        }
                        None => table_caption(&pane.view, shown),
                    };
                    v_flex()
                        .size_full()
                        .child(
                            h_flex()
                                .px_3()
                                .py_1()
                                .gap_2()
                                .items_center()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(caption),
                                )
                                .when(paged, |bar| {
                                    bar.when(offset > 0, |bar| {
                                        let prev = offset.saturating_sub(viewer::MAX_ROWS);
                                        bar.child(
                                            Button::new(("doc-prev", id))
                                                .small()
                                                .ghost()
                                                .label("◀ Prev")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.load_table_page(id, prev, window, cx)
                                                })),
                                        )
                                    })
                                    .when(truncated, |bar| {
                                        let next = offset + viewer::MAX_ROWS;
                                        bar.child(
                                            Button::new(("doc-next", id))
                                                .small()
                                                .ghost()
                                                .label("Next ▶")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.load_table_page(id, next, window, cx)
                                                })),
                                        )
                                    })
                                })
                                .child(div().w(px(240.)).child(Input::new(&pane.filter).small()))
                                .child(
                                    Button::new(("doc-stats", id))
                                        .small()
                                        .ghost()
                                        .label(if show_stats { "Stats ✓" } else { "Stats" })
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            state_for_stats.update(cx, |state, cx| {
                                                state.delegate_mut().toggle_stats();
                                                cx.notify();
                                            });
                                            cx.notify();
                                        })),
                                )
                                .child({
                                    let export_state = pane.state.clone();
                                    let suggested = path
                                        .as_deref()
                                        .map(|p| format!("{}_filtered.csv", viewer::variable_name(p)))
                                        .unwrap_or_else(|| "table.csv".to_string());
                                    Button::new(("doc-export", id))
                                        .small()
                                        .ghost()
                                        .label("Export…")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.export_table_grid(
                                                export_state.clone(),
                                                &suggested,
                                                cx,
                                            )
                                        }))
                                })
                                .when(path.as_deref().is_some_and(files::is_editable), |bar| {
                                    let path = path.clone();
                                    bar.child(
                                        Button::new("open-as-text")
                                            .small()
                                            .ghost()
                                            .label("Open as Text")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(path) = &path {
                                                    this.open_path(path, true, window, cx);
                                                }
                                            })),
                                    )
                                })
                                .when(
                                    format.is_some_and(crate::genome::is_track_format)
                                        && path.is_some(),
                                    |bar| {
                                        let path = path.clone();
                                        let fmt = *format;
                                        bar.child(
                                            Button::new(("doc-genome-track", id))
                                                .small()
                                                .ghost()
                                                .label("Genome Track")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    if let (Some(path), Some(fmt)) =
                                                        (path.clone(), fmt)
                                                    {
                                                        this.open_in_genome_browser(
                                                            path, fmt, window, cx,
                                                        );
                                                    }
                                                })),
                                        )
                                    },
                                )
                                .when(format.is_some(), |bar| {
                                    bar.child(
                                        Button::new("load-into-session")
                                            .small()
                                            .primary()
                                            .label("Load into Session")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.load_into_session(id, cx)
                                            })),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .flex_1()
                                .min_h_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .child(DataTable::new(&pane.state).stripe(true)),
                                )
                                .when(show_stats, |row| {
                                    row.child(
                                        div()
                                            .w(px(280.))
                                            .flex_none()
                                            .h_full()
                                            .border_l_1()
                                            .border_color(cx.theme().border)
                                            .child(self.render_column_stats(
                                                id,
                                                &stats,
                                                filter_for_stats.clone(),
                                                pane.state.clone(),
                                                cx,
                                            )),
                                    )
                                }),
                        )
                        .into_any_element()
                }
            },
        };

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .id("doc-tabs")
                    .h(px(32.))
                    .flex_none()
                    .overflow_x_scroll()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().title_bar)
                    .children(tabs),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    pub(super) fn render_bottom_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.layout.shows_extra_tools() {
            return v_flex()
                .size_full()
                .child(panel_heading("Console", cx))
                .child(div().flex_1().min_h_0().child(self.render_console(cx)))
                .into_any_element();
        }
        let selected = match self.bottom_tab {
            BottomTab::Console => 0,
            BottomTab::Terminal => 1,
        };
        let term_label = if self.term_running {
            "Run Command •"
        } else {
            "Run Command"
        };
        let body = match self.bottom_tab {
            BottomTab::Console => self.render_console(cx).into_any_element(),
            BottomTab::Terminal => self.render_terminal(cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .child(
                TabBar::new("bottom-tabs")
                    .selected_index(selected)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.bottom_tab = match *index {
                            1 => BottomTab::Terminal,
                            _ => BottomTab::Console,
                        };
                        cx.notify();
                    }))
                    .child(Tab::new().label("Console"))
                    .child(Tab::new().label(term_label)),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    pub(super) fn render_terminal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (output, input, warning, error, note) = (
            theme.foreground,
            theme.primary,
            theme.warning,
            theme.danger,
            theme.muted_foreground,
        );
        let border = theme.border;
        let mono = theme.mono_font_family.clone();
        let cwd_label = self.term_cwd.display().to_string();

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
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(note)
                            .child(cwd_label),
                    )
                    .when(self.term_running, |bar| {
                        bar.child(
                            Button::new("term-kill")
                                .small()
                                .danger()
                                .label("■ Kill")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.terminal.kill();
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("term-clear")
                            .small()
                            .ghost()
                            .label("Clear")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.term_lines.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("terminal-output")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.term_scroll)
                    .px_3()
                    .py_1()
                    .font_family(mono.clone())
                    .text_sm()
                    .when(self.term_lines.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .text_color(note)
                                .child("Run shell commands in the workspace directory (e.g. bl, samtools, bcftools, git)."),
                        )
                    })
                    .children(self.term_lines.iter().map(|line| {
                        let color = match line.kind {
                            LineKind::Output => output,
                            LineKind::Input => input,
                            LineKind::Warning => warning,
                            LineKind::Error => error,
                            LineKind::Note => note,
                        };
                        div().text_color(color).child(line.text.clone())
                    })),
            )
            .child(
                div()
                    .p_2()
                    .border_t_1()
                    .border_color(border)
                    .key_context("Term")
                    .on_action(cx.listener(Self::term_history_previous))
                    .on_action(cx.listener(Self::term_history_next))
                    .child(Input::new(&self.term_input).small()),
            )
    }

    pub(super) fn render_console(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (output, input, warning, error, note) = (
            theme.foreground,
            theme.primary,
            theme.warning,
            theme.danger,
            theme.muted_foreground,
        );

        v_flex()
            .size_full()
            .child(
                div()
                    .id("console")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.console_scroll)
                    .px_3()
                    .py_1()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_sm()
                    .children(self.console.iter().enumerate().map(|(index, line)| {
                        let number = self.console_dropped + index as u64;
                        gpui_kit::base::SelectableText::with_handle(
                            ("console-line", number),
                            self.console_selection.clone(),
                            line.text.clone(),
                        )
                        .document_order(number)
                        .text_style(gpui_kit::TextStyleRefinement {
                            color: Some(match line.kind {
                                LineKind::Output => output,
                                LineKind::Input => input,
                                LineKind::Warning => warning,
                                LineKind::Error => error,
                                LineKind::Note => note,
                            }),
                            ..Default::default()
                        })
                    })),
            )
            .child(
                div()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .key_context("Repl")
                    .on_action(cx.listener(Self::history_previous))
                    .on_action(cx.listener(Self::history_next))
                    .child(Input::new(&self.repl).small()),
            )
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let show_history = self.layout.shows_extra_tools();
        let alert = self.pipe_stages.iter().any(|s| s.failed || s.emptied);
        let xray_label = if alert {
            format!("Pipe X-Ray ({}) !", self.pipe_stages.len())
        } else {
            format!("Pipe X-Ray ({})", self.pipe_stages.len())
        };
        let active = if !show_history && self.inspector == InspectorTab::History {
            InspectorTab::Variables
        } else {
            self.inspector
        };
        let selected = match active {
            InspectorTab::Variables => 0,
            InspectorTab::PipeXRay => 1,
            InspectorTab::History => 2,
        };
        let body = match active {
            InspectorTab::Variables => self.render_variables(cx).into_any_element(),
            InspectorTab::PipeXRay => self.render_pipe_xray(cx).into_any_element(),
            InspectorTab::History => self.render_run_history(cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .child(
                TabBar::new("inspector-tabs")
                    .selected_index(selected)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.inspector = match *index {
                            1 => InspectorTab::PipeXRay,
                            2 => InspectorTab::History,
                            _ => InspectorTab::Variables,
                        };
                        cx.notify();
                    }))
                    .child(Tab::new().label(format!("Variables ({})", self.variables.len())))
                    .child(Tab::new().label(xray_label))
                    .when(show_history, |bar| {
                        bar.child(Tab::new().label(format!("History ({})", self.run_history.len())))
                    }),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    pub(super) fn render_run_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::run_history::RunStatus;

        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let warning = theme.warning;
        let danger = theme.danger;
        let border = theme.border;
        let muted_bg = theme.muted;
        let mono = theme.mono_font_family.clone();

        let has_records = !self.run_history.is_empty();
        let running = self.running;
        let rows: Vec<_> = self
            .run_history
            .newest_first()
            .map(|rec| {
                let (icon, color) = match &rec.status {
                    RunStatus::Running => ("●", primary),
                    RunStatus::Ok => ("✓", primary),
                    RunStatus::Stopped => ("■", warning),
                    RunStatus::Error(_) => ("✕", danger),
                };
                let mut meta = Vec::new();
                if let Some(elapsed) = &rec.elapsed {
                    meta.push(elapsed.clone());
                }
                if rec.results > 0 {
                    meta.push(format!(
                        "{} {}",
                        rec.results,
                        if rec.results == 1 { "result" } else { "results" }
                    ));
                }
                if rec.warnings > 0 {
                    meta.push(format!("{} warn", rec.warnings));
                }
                let meta_text = meta.join(" · ");
                let err_msg = match &rec.status {
                    RunStatus::Error(msg) => Some(msg.clone()),
                    _ => None,
                };
                let rec_replay = rec.clone();
                let source_copy = rec.source.clone();
                let id = rec.id;

                v_flex()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(border.opacity(0.5))
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().text_xs().text_color(color).child(icon))
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono.clone())
                                    .text_color(muted)
                                    .child(format!("#{id}")),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(muted_bg)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(rec.kind.badge()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .child(rec.label.clone()),
                            )
                            .when(!meta_text.is_empty(), |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .font_family(mono.clone())
                                        .text_color(muted)
                                        .child(meta_text),
                                )
                            })
                            .child(
                                Button::new(("hist-rerun", id))
                                    .small()
                                    .ghost()
                                    .disabled(running)
                                    .label("Re-run")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rerun_history_record(rec_replay.clone(), cx)
                                    })),
                            )
                            .child(
                                Button::new(("hist-copy", id))
                                    .small()
                                    .ghost()
                                    .label("Copy")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(
                                            gpui_kit::ClipboardItem::new_string(source_copy.clone()),
                                        );
                                        this.status = format!("Copied run #{id} to clipboard").into();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(!rec.preview.is_empty(), |card| {
                        card.child(
                            div()
                                .truncate()
                                .text_xs()
                                .font_family(mono.clone())
                                .text_color(muted)
                                .child(rec.preview.clone()),
                        )
                    })
                    .when_some(err_msg, |card, msg| {
                        card.child(div().truncate().text_xs().text_color(danger).child(msg))
                    })
            })
            .collect();

        v_flex()
            .size_full()
            .when(has_records, |panel| {
                panel.child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .gap_1()
                        .items_center()
                        .justify_end()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            Button::new("hist-export")
                                .small()
                                .ghost()
                                .label("Export .bl")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.export_run_history(window, cx)
                                })),
                        )
                        .child(
                            Button::new("hist-clear")
                                .small()
                                .ghost()
                                .label("Clear")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_history.clear();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id("run-history")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(!has_records, |list| {
                        list.child(
                            div()
                                .p_3()
                                .text_sm()
                                .text_color(muted)
                                .child("Runs, stepped statements, cells, and REPL commands are recorded here for replay or .bl export."),
                        )
                    })
                    .children(rows),
            )
    }

    pub(super) fn render_variables(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        div()
            .id("variables")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .when(self.variables.is_empty(), |list| {
                list.child(
                    div()
                        .p_3()
                        .text_color(muted)
                        .child("Variables defined by a run appear here."),
                )
            })
            .children(self.variables.iter().enumerate().map(|(index, variable)| {
                let name = variable.name.clone();
                let quick_action: Option<(&'static str, String)> = match variable.kind.as_str() {
                    "Table" => Some(("describe", format!("describe({})", variable.name))),
                    "List" => Some(("summary", format!("summary({})", variable.name))),
                    _ => None,
                };
                h_flex()
                    .id(("variable", index))
                    .cursor_pointer()
                    .items_center()
                    .hover(|row| row.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.view_variable(&name, cx)
                    }))
                    .px_3()
                    .py_1()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border.opacity(0.5))
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(variable.name.clone()),
                    )
                    .child(div().text_color(muted).child(variable.kind.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .text_color(muted)
                            .child(variable.summary.clone()),
                    )
                    .when_some(quick_action, |row, (label, expr)| {
                        row.child(
                            Button::new(("var-quick", index))
                                .small()
                                .ghost()
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.run_variable_helper(expr.clone(), cx);
                                })),
                        )
                    })
            }))
    }

    pub(super) fn render_pipe_xray(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let warning = theme.warning;
        let danger = theme.danger;
        let primary = theme.primary;
        let border = theme.border;
        let hover_bg = theme.list_hover;
        let mono = theme.mono_font_family.clone();

        let has_failure = self.pipe_stages.iter().any(|s| s.failed);
        let has_emptied = self.pipe_stages.iter().any(|s| s.emptied);
        let summary_color = if has_failure {
            danger
        } else if has_emptied {
            warning
        } else {
            muted
        };

        v_flex()
            .size_full()
            .when(!self.pipe_stages.is_empty(), |panel| {
                panel.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(summary_color)
                        .border_b_1()
                        .border_color(border)
                        .child(crate::pipe_xray::summary(&self.pipe_stages)),
                )
            })
            .child(
                div()
                    .id("pipe-xray")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_sm()
                    .when(self.pipe_stages.is_empty(), |list| {
                        let message = if self.trace_pipes {
                            "Run a script with |> stages to inspect row counts and timings."
                        } else {
                            "Pipe X-Ray is off. Enable X-Ray in the toolbar or Run menu."
                        };
                        list.child(div().p_3().text_color(muted).child(message))
                    })
                    .children(self.pipe_stages.iter().enumerate().map(|(index, stage)| {
                        let file = stage.file.clone();
                        let line = stage.line;
                        let accent = if stage.failed {
                            danger
                        } else if stage.emptied {
                            warning
                        } else {
                            primary
                        };
                        let flow_color = if stage.failed {
                            danger
                        } else if stage.emptied {
                            warning
                        } else {
                            muted
                        };
                        let mut flow = stage.flow_label();
                        if stage.emptied {
                            flow.push_str(" · emptied here");
                        } else if stage.failed && stage.calls > 1 {
                            flow.push_str(&format!(
                                " · failed {}/{}",
                                group_thousands(stage.failures as usize),
                                group_thousands(stage.calls as usize)
                            ));
                        }
                        let timing = if stage.calls > 1 {
                            format!("{} (×{})", stage.elapsed_text, group_thousands(stage.calls as usize))
                        } else {
                            stage.elapsed_text.clone()
                        };
                        let bar_width = stage.time_share.clamp(0.02, 1.0);

                        v_flex()
                            .id(("pipe-stage", index))
                            .cursor_pointer()
                            .hover(move |row| row.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.jump_to_stage(file.clone(), line, window, cx)
                            }))
                            .px_3()
                            .py_1()
                            .gap_1()
                            .border_b_1()
                            .border_color(border.opacity(0.5))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .font_family(mono.clone())
                                            .text_color(muted)
                                            .child(stage.place.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone())
                                            .child(stage.stage.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(timing),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(flow_color)
                                    .child(flow),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(3.))
                                    .bg(border.opacity(0.4))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui_kit::relative(bar_width))
                                            .bg(accent),
                                    ),
                            )
                    })),
            )
    }

    pub(super) fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let body = match self.results.get(self.selected_result) {
            None => div()
                .size_full()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child("Tables and plots a run displays appear here.")
                .into_any_element(),
            Some(Shown::Table(pane)) => {
                let index = self.selected_result;
                let (shown, show_stats, stats) = {
                    let grid = pane.state.read(cx).delegate();
                    (grid.shown(), grid.show_stats, grid.stats.clone())
                };
                let state_for_stats = pane.state.clone();
                let filter_for_stats = pane.filter.clone();
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(table_caption(&pane.view, shown)),
                            )
                            .child(div().w(px(155.)).child(Input::new(&pane.filter).small()))
                            .child(
                                Button::new(("result-stats", index))
                                    .small()
                                    .ghost()
                                    .label(if show_stats { "Stats ✓" } else { "Stats" })
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        state_for_stats.update(cx, |state, cx| {
                                            state.delegate_mut().toggle_stats();
                                            cx.notify();
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child({
                                let export_state = pane.state.clone();
                                let suggested = format!("table_{}.csv", index + 1);
                                Button::new(("result-export", index))
                                    .small()
                                    .ghost()
                                    .label("Export…")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.export_table_grid(
                                            export_state.clone(),
                                            &suggested,
                                            cx,
                                        )
                                    }))
                            })
                            .child(
                                Button::new(("table-open", index))
                                    .small()
                                    .ghost()
                                    .label("Tab")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_table_in_tab(index, window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(DataTable::new(&pane.state).stripe(true)),
                    )
                    .when(show_stats, |col| {
                        col.child(
                            div()
                                .h(px(210.))
                                .flex_none()
                                .w_full()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(self.render_column_stats(
                                    10_000 + index,
                                    &stats,
                                    filter_for_stats.clone(),
                                    pane.state.clone(),
                                    cx,
                                )),
                        )
                    })
                    .into_any_element()
            }
            Some(Shown::Plot { image, .. }) => {
                let index = self.selected_result;
                let scale_label = self.png_preset.label();
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .gap_1()
                            .justify_end()
                            .child(
                                Button::new("plot-open")
                                    .small()
                                    .ghost()
                                    .label("Tab")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_plot_in_tab(index, cx)
                                    })),
                            )
                            .child(
                                Button::new("plot-copy-png")
                                    .small()
                                    .ghost()
                                    .label("Copy PNG")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_plot(index, PlotFile::Png, cx)
                                    })),
                            )
                            .child(
                                Button::new("plot-copy-svg")
                                    .small()
                                    .ghost()
                                    .label("Copy SVG")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_plot(index, PlotFile::Svg, cx)
                                    })),
                            )
                            .child(
                                Button::new("plot-scale")
                                    .small()
                                    .ghost()
                                    .label(format!("PNG {scale_label}"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cycle_png_preset(cx)
                                    })),
                            )
                            .child(
                                Button::new("plot-svg")
                                    .small()
                                    .ghost()
                                    .label("Save SVG…")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_plot(index, PlotFile::Svg, cx)
                                    })),
                            )
                            .child(
                                Button::new("plot-png")
                                    .small()
                                    .ghost()
                                    .label("Save PNG…")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_plot(index, PlotFile::Png, cx)
                                    })),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(picture(image, 8.)))
                    .into_any_element()
            }
        };

        v_flex()
            .size_full()
            .child(
                TabBar::new("results")
                    .selected_index(self.selected_result)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.selected_result = *index;
                        cx.notify();
                    }))
                    .children(self.results.iter().enumerate().map(|(index, shown)| {
                        let kind = match shown {
                            Shown::Table(_) => "Table",
                            Shown::Plot { .. } => "Plot",
                        };
                        Tab::new().label(format!("{kind} {}", index + 1))
                    })),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    pub(super) fn render_column_stats(
        &self,
        scope_id: usize,
        stats: &[crate::table_stats::ColumnSummary],
        filter_input: Entity<InputState>,
        table_state: Entity<TableState<Grid>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use crate::table_stats::{format_stat, ColumnDetail};

        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let warning = theme.warning;
        let primary = theme.primary;
        let border = theme.border;
        let hover_bg = theme.list_hover;
        let mono = theme.mono_font_family.clone();

        let scatter_pair = {
            let grid = table_state.read(cx).delegate();
            grid.scatter_x.zip(grid.scatter_y).and_then(|(x, y)| {
                let xn = grid.view.columns.get(x)?.clone();
                let yn = grid.view.columns.get(y)?.clone();
                Some((xn, yn))
            })
        };

        v_flex()
            .size_full()
            .child(panel_heading(
                format!("Column Stats ({} cols)", stats.len()),
                cx,
            ))
            .when_some(scatter_pair, |col, (x_name, y_name)| {
                let s_x = table_state.clone();
                let s_y = table_state.clone();
                let s_scat = table_state.clone();
                let s_volc = table_state.clone();
                col.child(
                    h_flex()
                        .px_2()
                        .py_1()
                        .gap_1()
                        .flex_wrap()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            Button::new(("sc-x", scope_id))
                                .small()
                                .ghost()
                                .label(format!("X: {x_name}"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    s_x.update(cx, |st, cx| {
                                        st.delegate_mut().cycle_scatter_x();
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("sc-y", scope_id))
                                .small()
                                .ghost()
                                .label(format!("Y: {y_name}"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    s_y.update(cx, |st, cx| {
                                        st.delegate_mut().cycle_scatter_y();
                                        cx.notify();
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("sc-plot", scope_id))
                                .small()
                                .ghost()
                                .label("Scatter")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.quick_scatter_plot(s_scat.clone(), false, cx)
                                })),
                        )
                        .child(
                            Button::new(("sc-volc", scope_id))
                                .small()
                                .ghost()
                                .label("Volcano")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.quick_scatter_plot(s_volc.clone(), true, cx)
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id(("col-stats-list", scope_id))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_xs()
                    .when(stats.is_empty(), |list| {
                        list.child(div().p_3().text_color(muted).child("No columns to summarize."))
                    })
                    .children(stats.iter().enumerate().map(|(col_ix, col)| {
                        let missing_text = if col.missing == 0 {
                            "0 NA".to_string()
                        } else {
                            format!(
                                "{} NA ({:.1}%)",
                                group_thousands(col.missing),
                                col.missing_pct()
                            )
                        };
                        let missing_color = if col.missing > 0 { warning } else { muted };
                        let unique_text = format!("{} uniq", group_thousands(col.unique));

                        let detail_el = match &col.detail {
                            ColumnDetail::Empty => div()
                                .text_color(muted)
                                .child("All values missing")
                                .into_any_element(),
                            ColumnDetail::Numeric(num) => v_flex()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .h(px(28.))
                                        .w_full()
                                        .items_end()
                                        .gap(px(2.))
                                        .px_1()
                                        .pt_1()
                                        .rounded_sm()
                                        .bg(border.opacity(0.2))
                                        .children(num.bins.iter().map(|&height| {
                                            if height <= 0.0 {
                                                div().flex_1().h(px(1.)).bg(border.opacity(0.5))
                                            } else {
                                                div()
                                                    .flex_1()
                                                    .h(gpui_kit::relative(height.clamp(0.08, 1.0)))
                                                    .bg(primary)
                                            }
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .font_family(mono.clone())
                                        .text_color(muted)
                                        .child(format!("min {}", format_stat(num.min)))
                                        .child(format!("med {}", format_stat(num.median)))
                                        .child(format!("max {}", format_stat(num.max))),
                                )
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .font_family(mono.clone())
                                        .text_color(muted)
                                        .child(format!(
                                            "μ {} ± {}",
                                            format_stat(num.mean),
                                            format_stat(num.sd)
                                        ))
                                        .child(format!(
                                            "IQR {}–{}",
                                            format_stat(num.q25),
                                            format_stat(num.q75)
                                        )),
                                )
                                .into_any_element(),
                            ColumnDetail::Categorical(top) => {
                                let col_name = col.name.clone();
                                v_flex()
                                    .gap_0p5()
                                    .children(top.iter().enumerate().map(|(cat_ix, item)| {
                                        let filter_input = filter_input.clone();
                                        let clause = format_filter_clause(&col_name, &item.value);
                                        let share = item.share.clamp(0.03, 1.0);
                                        v_flex()
                                            .id(("cat-bar", scope_id * 10_000 + col_ix * 16 + cat_ix))
                                            .cursor_pointer()
                                            .rounded_sm()
                                            .px_1()
                                            .py_0p5()
                                            .hover(move |row| row.bg(hover_bg))
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let current =
                                                    filter_input.read(cx).value().to_string();
                                                let next = if current.trim().is_empty() {
                                                    clause.clone()
                                                } else if current.contains(&clause) {
                                                    current
                                                } else {
                                                    format!("{} {clause}", current.trim_end())
                                                };
                                                filter_input.update(cx, |input, cx| {
                                                    input.set_value(next, window, cx)
                                                });
                                            }))
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .font_family(mono.clone())
                                                            .child(item.value.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_color(muted)
                                                            .child(group_thousands(item.count)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(2.))
                                                    .bg(border.opacity(0.35))
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(gpui_kit::relative(share))
                                                            .bg(primary),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            }
                        };

                        let can_plot = !matches!(col.detail, ColumnDetail::Empty);
                        let plot_state = table_state.clone();
                        v_flex()
                            .px_3()
                            .py_2()
                            .gap_1()
                            .border_b_1()
                            .border_color(border.opacity(0.5))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone())
                                            .child(col.name.clone()),
                                    )
                                    .child(div().text_color(muted).child(col.kind))
                                    .child(div().text_color(muted).child(unique_text))
                                    .child(div().text_color(missing_color).child(missing_text))
                                    .when(can_plot, |row| {
                                        row.child(
                                            Button::new(("col-plot", scope_id * 1_000 + col_ix))
                                                .small()
                                                .ghost()
                                                .label("Plot")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.quick_plot_column(
                                                        plot_state.clone(),
                                                        col_ix,
                                                        cx,
                                                    )
                                                })),
                                        )
                                    }),
                            )
                            .child(detail_el)
                    })),
            )
    }

}
