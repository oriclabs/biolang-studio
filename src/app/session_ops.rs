use super::*;

impl Studio {
    // ---- session ---------------------------------------------------------

    pub(super) fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Started => {}
            Event::Output(text) => {
                self.push_output(&text);
                if let Some(doc_id) = self.active_api_doc {
                    if let Some(idx) = self.doc_index(doc_id) {
                        if let DocKind::ApiClient(api) = &mut self.docs[idx].kind {
                            if let Some(resp) = &mut api.response {
                                resp.raw_output.push_str(&text);
                            }
                        }
                    }
                }
                if let Some((doc_id, cell_id)) = self.active_cell {
                    let hide_output = self.nb_cell_hides_output(doc_id, cell_id, cx);
                    if !hide_output {
                        if let Some(cell) = self.nb_cell_mut(doc_id, cell_id) {
                            cell.push_output(&text);
                        }
                    }
                }
            }
            Event::Warning(message) => {
                self.run_history.note_warning();
                self.flush_partial();
                for (index, line) in message.lines().enumerate() {
                    let text = if index == 0 {
                        format!("Warning: {line}")
                    } else {
                        format!("         {line}")
                    };
                    self.push_line(&text, LineKind::Warning);
                    if let Some((doc_id, cell_id)) = self.active_cell {
                        if let Some(cell) = self.nb_cell_mut(doc_id, cell_id) {
                            cell.flush_partial();
                            cell.output.push(ConsoleLine {
                                text: text.into(),
                                kind: LineKind::Warning,
                            });
                        }
                    }
                }
            }
            Event::Result(view) => {
                self.run_history.note_result();
                if let Some(doc_id) = self.active_api_doc {
                    if let ResultView::Table(table_view) = &view {
                        if let Some(idx) = self.doc_index(doc_id) {
                            if let DocKind::ApiClient(api) = &mut self.docs[idx].kind {
                                if let Some(resp) = &mut api.response {
                                    resp.pending_table = Some(table_view.clone());
                                    api.resp_tab = ApiRespTab::Table;
                                }
                            }
                        }
                    }
                }
                if let Some((doc_id, cell_id)) = self.active_cell {
                    if !self.nb_cell_hides_output(doc_id, cell_id, cx) {
                        if let Some(cell) = self.nb_cell_mut(doc_id, cell_id) {
                            cell.pending.push(view.clone());
                        }
                    }
                }
                // Building a grid needs a window; results are queued as data
                // and given their UI state on the next frame that has one.
                self.pending.push(view);
            }
            Event::Finished {
                error,
                stopped,
                elapsed,
                variables,
                pipe_stages,
            } => {
                self.flush_partial();
                self.running = false;
                self.run_history.finish(elapsed, error.as_deref(), stopped);
                if self.last_run_was_script || !pipe_stages.is_empty() {
                    let spotlight = pipe_stages.iter().any(|stage| stage.failed || stage.emptied);
                    self.pipe_stages = pipe_stages;
                    if spotlight && self.trace_pipes {
                        self.inspector = InspectorTab::PipeXRay;
                    }
                }
                *self.known_variables.borrow_mut() = variables.clone();
                self.variables = variables;
                let seconds = elapsed.as_secs_f64();
                let took = if seconds < 1.0 {
                    format!("{:.0} ms", seconds * 1000.0)
                } else {
                    format!("{seconds:.2} s")
                };
                if let Some(doc_id) = self.active_api_doc.take() {
                    if let Some(idx) = self.doc_index(doc_id) {
                        if let DocKind::ApiClient(api) = &mut self.docs[idx].kind {
                            if let Some(resp) = &mut api.response {
                                resp.elapsed = took.clone();
                                if let Some(err) = &error {
                                    resp.ok = false;
                                    resp.status_badge = "ERROR".to_string();
                                    resp.error = Some(err.clone());
                                    resp.size_label = crate::api_client::format_bytes(err.len());
                                    api.resp_tab = ApiRespTab::Pretty;
                                } else if stopped {
                                    resp.ok = false;
                                    resp.status_badge = "STOPPED".to_string();
                                } else {
                                    resp.ok = true;
                                    resp.status_badge = "200 OK".to_string();
                                    resp.size_label =
                                        crate::api_client::format_bytes(resp.raw_output.len());
                                    resp.pretty_output =
                                        crate::api_client::pretty_format_response(&resp.raw_output);
                                    if resp.pending_table.is_none() && resp.table.is_none() {
                                        api.resp_tab = ApiRespTab::Pretty;
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some((doc_id, cell_id)) = self.active_cell.take() {
                    let err_clone = error.clone();
                    if let Some(cell) = self.nb_cell_mut(doc_id, cell_id) {
                        cell.flush_partial();
                        cell.elapsed = Some(took.clone());
                        cell.failed = err_clone.is_some();
                        if let Some(message) = err_clone {
                            for line in message.lines() {
                                cell.output.push(ConsoleLine {
                                    text: line.to_string().into(),
                                    kind: LineKind::Error,
                                });
                            }
                        }
                    }
                    if error.is_some() || stopped {
                        self.cell_queue.clear();
                    } else if let Some((next_doc, next_cell)) = self.cell_queue.pop_front() {
                        self.launch_notebook_cell(next_doc, next_cell, cx);
                    }
                }
                match error {
                    Some(message) => {
                        let first = message.lines().next().unwrap_or("Run failed").to_string();
                        for line in message.lines() {
                            self.push_line(line, LineKind::Error);
                        }
                        self.last_error = Some(format!("Run failed: {first}").into());
                        self.status = format!("Failed after {took}").into();
                    }
                    None if stopped => {
                        self.push_line("── stopped", LineKind::Note);
                        self.status = format!("Stopped after {took}").into();
                    }
                    None => {
                        self.last_error = None;
                        self.status = format!("Finished in {took}").into();
                    }
                }
            }
        }
        let _ = cx;
    }

    pub(super) fn run_script(&mut self, _: &RunScript, _: &mut Window, cx: &mut Context<Self>) {
        self.run_active(cx);
    }

    /// Run the whole script (or all cells of a notebook) in the active tab.
    pub(super) fn run_active(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        if let Some(doc) = self.active_doc() {
            if matches!(doc.kind, DocKind::Notebook(_)) {
                let id = doc.id;
                self.run_all_notebook_cells(id, cx);
                return;
            }
        }
        let Some(editor) = self.active_editor() else {
            self.status = "Nothing to run: this tab is not a script".into();
            cx.notify();
            return;
        };
        let source = editor.read(cx).value().to_string();
        if source.trim().is_empty() {
            return;
        }
        let name = self.active_doc().map(Doc::title).unwrap_or_default();
        self.push_line(&format!("── run {name}"), LineKind::Note);
        self.last_run_was_script = true;
        self.start(
            crate::run_history::RunKind::Script,
            name,
            source,
            self.active_path(),
            false,
            0,
            cx,
        );
    }

    /// Run the selection, or with nothing selected the statement under the
    /// cursor, then move the cursor to the next statement. In a notebook tab,
    /// runs the selected code cell and advances selection to the next code cell.
    pub(super) fn run_selection(&mut self, _: &RunSelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        if let Some(doc) = self.active_doc() {
            if let DocKind::Notebook(nb) = &doc.kind {
                let doc_id = doc.id;
                let selected = nb.selected;
                let cell_id = nb
                    .cells
                    .get(selected)
                    .filter(|c| c.kind == crate::notebook::CellKind::Code)
                    .map(|c| c.id);
                if let Some(cell_id) = cell_id {
                    self.run_notebook_cell(doc_id, cell_id, cx);
                    if let Some(DocKind::Notebook(nb)) =
                        self.doc_index(doc_id).map(|i| &mut self.docs[i].kind)
                    {
                        if let Some(next_idx) = nb
                            .cells
                            .iter()
                            .enumerate()
                            .skip(selected + 1)
                            .find(|(_, c)| c.kind == crate::notebook::CellKind::Code)
                            .map(|(i, _)| i)
                        {
                            nb.selected = next_idx;
                        }
                    }
                    cx.notify();
                }
                return;
            }
        }
        let Some(editor) = self.active_editor() else {
            return;
        };
        let (source, selected, cursor) = {
            let editor = editor.read(cx);
            (
                editor.value().to_string(),
                editor.selected_range(),
                editor.cursor(),
            )
        };
        let (code, start_offset) = if selected.is_empty() {
            let step = crate::select::step_at(&source, cursor);
            let position = position_of(&source, step.next);
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(position, window, cx)
            });
            let start = step.run.start;
            (source.get(step.run).unwrap_or_default().to_string(), start)
        } else {
            let start = selected.start;
            (source.get(selected).unwrap_or_default().to_string(), start)
        };
        let code = code.trim_end().to_string();
        if code.trim().is_empty() {
            return;
        }
        let line_offset = source[..start_offset.min(source.len())]
            .matches('\n')
            .count();
        // Echo it the way a console shows continued input.
        for (index, line) in code.lines().enumerate() {
            let prompt = if index == 0 { "bl> " } else { "  + " };
            self.push_line(&format!("{prompt}{line}"), LineKind::Input);
        }
        self.last_run_was_script = false;
        let step_label = format!(
            "{}:{}",
            self.active_doc().map(Doc::title).unwrap_or_else(|| "step".into()),
            line_offset + 1
        );
        self.start(
            crate::run_history::RunKind::Step,
            step_label,
            code,
            self.active_path(),
            true,
            line_offset,
            cx,
        );
    }

    pub(super) fn toggle_pipe_trace(&mut self, _: &TogglePipeTrace, _: &mut Window, cx: &mut Context<Self>) {
        self.trace_pipes = !self.trace_pipes;
        self.persist_workspace();
        self.status = if self.trace_pipes {
            "Pipe X-Ray enabled".into()
        } else {
            "Pipe X-Ray disabled".into()
        };
        cx.notify();
    }

    pub(super) fn persist_workspace(&self) {
        if self.restoring_workspace {
            return;
        }
        let open_tabs = self
            .docs
            .iter()
            .filter_map(|doc| {
                let path = doc.path.clone()?;
                Some(crate::settings::OpenTab {
                    path,
                    as_text: doc.editor().is_some(),
                })
            })
            .collect();
        let state = crate::settings::WorkspaceState {
            workspace: self.workspace.clone(),
            open_tabs,
            active_tab: self.active_path(),
            trace_pipes: self.trace_pipes,
            layout: self.layout.word().to_string(),
        };
        crate::settings::save_workspace(&state);
    }

    pub(super) fn jump_to_stage(
        &mut self,
        file: Option<PathBuf>,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = file {
            self.open_path(&path, true, window, cx);
        }
        if let Some(editor) = self.active_editor() {
            let position = Position::new(line.saturating_sub(1) as u32, 0);
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(position, window, cx);
                editor.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn stop_run(&mut self, _: &StopRun, _: &mut Window, cx: &mut Context<Self>) {
        self.cell_queue.clear();
        if self.running {
            self.session.stop();
            self.status = "Stopping…".into();
            cx.notify();
        }
    }

    pub(super) fn restart_session(&mut self, _: &RestartSession, window: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            self.report_error("Stop the active run before restarting the session", cx);
            return;
        }
        if self.variables.is_empty() {
            self.perform_restart_session(cx);
            return;
        }
        let count = self.variables.len();
        let detail = format!(
            "All {count} session {} and runtime state will be cleared.",
            if count == 1 { "variable" } else { "variables" }
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            "Restart BioLang session?",
            Some(&detail),
            &["Restart", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if let Ok(0) = answer.await {
                let _ = this.update(cx, |this, cx| this.perform_restart_session(cx));
            }
        })
        .detach();
    }

    pub(super) fn perform_restart_session(&mut self, cx: &mut Context<Self>) {
        self.cell_queue.clear();
        self.active_cell = None;
        self.next_exec_count = 1;
        self.pipe_stages.clear();
        self.variables.clear();
        self.known_variables.borrow_mut().clear();
        self.last_error = None;
        self.push_line("── session restarted", LineKind::Note);
        self.session.send(Command::Reset);
        self.status = "Session restarted".into();
        cx.notify();
    }

    pub(super) fn report_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let msg = message.into();
        self.last_error = Some(msg.clone().into());
        self.status = msg.into();
        cx.notify();
    }

    pub(super) fn run_repl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let source = self.repl.read(cx).value().to_string();
        if source.trim().is_empty() {
            return;
        }
        self.repl
            .update(cx, |repl, cx| repl.set_value("", window, cx));
        self.history.push(&source);
        self.history.save_for_project(self.workspace.as_deref());
        self.push_line(&format!("bl> {source}"), LineKind::Input);
        self.last_run_was_script = false;
        self.start(
            crate::run_history::RunKind::Repl,
            "REPL".to_string(),
            source,
            None,
            true,
            0,
            cx,
        );
    }

    pub(super) fn history_previous(&mut self, _: &HistoryPrevious, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.repl.read(cx).value().to_string();
        if let Some(entry) = self.history.previous(&current).map(str::to_string) {
            self.repl
                .update(cx, |repl, cx| repl.set_value(entry, window, cx));
        }
    }

    pub(super) fn history_next(&mut self, _: &HistoryNext, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.history.next().map(str::to_string) {
            self.repl
                .update(cx, |repl, cx| repl.set_value(entry, window, cx));
        }
    }

    // ---- terminal --------------------------------------------------------

    pub(super) fn run_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.term_running {
            return;
        }
        let command = self.term_input.read(cx).value().to_string();
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        self.term_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.term_history.push(trimmed);
        if trimmed.eq_ignore_ascii_case("clear") || trimmed.eq_ignore_ascii_case("cls") {
            self.term_lines.clear();
            cx.notify();
            return;
        }
        self.push_term_line(&format!("$ {trimmed}"), LineKind::Input);
        self.term_running = true;
        self.terminal.run(trimmed.to_string(), self.term_cwd.clone());
        cx.notify();
    }

    pub(super) fn on_term_event(&mut self, event: crate::terminal::TermEvent, _cx: &mut Context<Self>) {
        use crate::terminal::TermEvent;
        match event {
            TermEvent::Started { .. } => {}
            TermEvent::Stdout(text) => {
                for line in text.lines() {
                    self.push_term_line(line, LineKind::Output);
                }
            }
            TermEvent::Stderr(text) => {
                for line in text.lines() {
                    self.push_term_line(line, LineKind::Error);
                }
            }
            TermEvent::CwdChanged(dir) => {
                self.term_cwd = dir.clone();
                self.push_term_line(&format!("── {}", dir.display()), LineKind::Note);
            }
            TermEvent::Finished {
                exit_code,
                killed,
                elapsed,
            } => {
                self.term_running = false;
                let ms = elapsed.as_secs_f64() * 1000.0;
                let took = if ms < 1000.0 {
                    format!("{ms:.0} ms")
                } else {
                    format!("{:.2} s", ms / 1000.0)
                };
                if killed {
                    self.push_term_line(&format!("── killed after {took}"), LineKind::Warning);
                } else if let Some(code) = exit_code.filter(|&c| c != 0) {
                    self.push_term_line(
                        &format!("── exit {code} ({took})"),
                        LineKind::Error,
                    );
                }
            }
        }
    }

    pub(super) fn push_term_line(&mut self, text: &str, kind: LineKind) {
        self.term_lines.push(ConsoleLine {
            text: text.to_string().into(),
            kind,
        });
        if self.term_lines.len() > MAX_CONSOLE_LINES {
            let excess = self.term_lines.len() - MAX_CONSOLE_LINES;
            self.term_lines.drain(..excess);
        }
        self.term_scroll.scroll_to_bottom();
    }

    pub(super) fn term_history_previous(
        &mut self,
        _: &TermHistoryPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.term_input.read(cx).value().to_string();
        if let Some(entry) = self.term_history.previous(&current).map(str::to_string) {
            self.term_input
                .update(cx, |input, cx| input.set_value(entry, window, cx));
        }
    }

    pub(super) fn term_history_next(
        &mut self,
        _: &TermHistoryNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.term_history.next().map(str::to_string) {
            self.term_input
                .update(cx, |input, cx| input.set_value(entry, window, cx));
        }
    }

    pub(super) fn start(
        &mut self,
        kind: crate::run_history::RunKind,
        label: String,
        source: String,
        file: Option<PathBuf>,
        echo_value: bool,
        line_offset: usize,
        cx: &mut Context<Self>,
    ) {
        self.run_history
            .begin(kind, label, source.clone(), file.clone(), echo_value, line_offset);
        self.running = true;
        self.status = "Running…".into();
        self.session.send(Command::Run {
            source,
            file,
            echo_value,
            trace: self.trace_pipes,
            line_offset,
        });
        cx.notify();
    }

    pub(super) fn rerun_history_record(&mut self, record: crate::run_history::RunRecord, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.push_line(&format!("── replay #{} ({})", record.id, record.label), LineKind::Note);
        self.last_run_was_script = record.kind == crate::run_history::RunKind::Script;
        self.start(
            record.kind,
            format!("replay {}", record.label),
            record.source,
            record.file,
            record.echo_value,
            record.line_offset,
            cx,
        );
    }

    pub(super) fn export_run_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let script = self.run_history.export_script();
        self.add_script(None, "session_log.bl", &script, window, cx);
        self.status = "Exported session log to session_log.bl".into();
        cx.notify();
    }

    pub(super) fn quick_plot_column(
        &mut self,
        table_state: Entity<TableState<Grid>>,
        col_ix: usize,
        cx: &mut Context<Self>,
    ) {
        let (view, order) = {
            let grid = table_state.read(cx).delegate();
            (grid.view.clone(), grid.order.clone())
        };
        let Some((title, svg)) = crate::table_stats::quick_plot_svg(&view, &order, col_ix) else {
            self.status = "Column has no non-missing values to plot".into();
            cx.notify();
            return;
        };
        let image = Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            svg.as_bytes().to_vec(),
        ));
        self.results.push(Shown::Plot {
            svg: svg.into(),
            image,
        });
        if self.results.len() > MAX_RESULTS {
            let excess = self.results.len() - MAX_RESULTS;
            self.results.drain(..excess);
        }
        self.selected_result = self.results.len() - 1;
        if self.layout == LayoutMode::Focus {
            self.layout = LayoutMode::Analysis;
        }
        self.status = format!("Plotted {title} ({} rows)", group_thousands(order.len())).into();
        cx.notify();
    }

    pub(super) fn quick_scatter_plot(
        &mut self,
        table_state: Entity<TableState<Grid>>,
        neg_log10_y: bool,
        cx: &mut Context<Self>,
    ) {
        let (view, order, x_col, y_col) = {
            let grid = table_state.read(cx).delegate();
            (
                grid.view.clone(),
                grid.order.clone(),
                grid.scatter_x,
                grid.scatter_y,
            )
        };
        let (Some(x_col), Some(y_col)) = (x_col, y_col) else {
            self.status = "Need at least 2 numeric columns to scatter plot".into();
            cx.notify();
            return;
        };
        let Some((title, svg)) =
            crate::table_stats::scatter_plot_svg(&view, &order, x_col, y_col, neg_log10_y)
        else {
            self.status = "Not enough numeric pairs to scatter plot".into();
            cx.notify();
            return;
        };
        let image = Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            svg.as_bytes().to_vec(),
        ));
        self.results.push(Shown::Plot {
            svg: svg.into(),
            image,
        });
        if self.results.len() > MAX_RESULTS {
            let excess = self.results.len() - MAX_RESULTS;
            self.results.drain(..excess);
        }
        self.selected_result = self.results.len() - 1;
        if self.layout == LayoutMode::Focus {
            self.layout = LayoutMode::Analysis;
        }
        self.status = format!("Plotted {title} ({} rows)", group_thousands(order.len())).into();
        cx.notify();
    }

    // ---- console ---------------------------------------------------------

    pub(super) fn push_output(&mut self, text: &str) {
        self.console_partial.push_str(text);
        while let Some(newline) = self.console_partial.find('\n') {
            let line: String = self.console_partial.drain(..=newline).collect();
            self.push_line(line.trim_end_matches(['\n', '\r']), LineKind::Output);
        }
    }

    pub(super) fn flush_partial(&mut self) {
        if !self.console_partial.is_empty() {
            let line = std::mem::take(&mut self.console_partial);
            self.push_line(&line, LineKind::Output);
        }
    }

    pub(super) fn push_line(&mut self, text: &str, kind: LineKind) {
        // An empty div has no height, so a blank line would vanish.
        let text = if text.is_empty() { " " } else { text };
        self.console.push(ConsoleLine {
            text: SharedString::from(text.to_string()),
            kind,
        });
        if self.console.len() > MAX_CONSOLE_LINES {
            let excess = self.console.len() - MAX_CONSOLE_LINES;
            self.console.drain(..excess);
            self.console_dropped += excess as u64;
        }
        self.console_scroll.scroll_to_bottom();
    }

}
