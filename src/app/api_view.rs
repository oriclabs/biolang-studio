use super::*;

impl Studio {
    // ---- bio api client --------------------------------------------------

    pub(super) fn open_api_client(&mut self, _: &OpenApiClient, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .docs
            .iter()
            .position(|doc| matches!(doc.kind, DocKind::ApiClient(_)))
        {
            self.activate(index, cx);
            return;
        }
        let doc_id = self.next_doc;
        let ep = &crate::api_client::ENDPOINTS[0];
        let (param_inputs, mut subs) = Self::build_api_param_inputs(doc_id, ep, window, cx);
        let var_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("result variable")
                .default_value(ep.default_var.to_string())
        });
        let http_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://rest.ensembl.org/info/ping?content-type=application/json")
                .default_value("https://rest.ensembl.org/info/ping?content-type=application/json")
        });
        let hdr_k = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Header name")
                .default_value("Accept")
        });
        let hdr_v = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Header value")
                .default_value("application/json")
        });
        let http_body = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("json")
                .default_value("{\n  \"gene\": \"TP53\"\n}".to_string())
        });
        for entity in [&var_input, &http_url, &hdr_k, &hdr_v] {
            subs.push(cx.subscribe_in(entity, window, move |this, _, event: &InputEvent, _, cx| {
                match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.api_run(doc_id, cx),
                    _ => {}
                }
            }));
        }
        subs.push(cx.subscribe_in(
            &http_body,
            window,
            move |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        self.push_doc(
            None,
            "Bio API Client",
            DocKind::ApiClient(ApiClientState {
                mode: ApiClientMode::BioDb,
                req_tab: ApiReqTab::Params,
                resp_tab: ApiRespTab::Pretty,
                service: ep.service,
                endpoint_index: 0,
                param_inputs,
                var_input,
                http_method: crate::api_client::HttpMethod::Get,
                http_url,
                header_rows: vec![(hdr_k, hdr_v)],
                http_body,
                response: None,
                _subs: subs,
            }),
        );
        self.status = "Bio API Client opened".into();
        cx.notify();
    }

    pub(super) fn api_add_header(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let k = cx.new(|cx| InputState::new(window, cx).placeholder("Header name"));
        let v = cx.new(|cx| InputState::new(window, cx).placeholder("Header value"));
        let s1 = cx.subscribe_in(&k, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let s2 = cx.subscribe_in(&v, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        if let DocKind::ApiClient(state) = &mut self.docs[idx].kind {
            state.header_rows.push((k, v));
            state._subs.push(s1);
            state._subs.push(s2);
        }
        cx.notify();
    }

    pub(super) fn api_remove_header(&mut self, doc_id: usize, row_ix: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        if let DocKind::ApiClient(state) = &mut self.docs[idx].kind {
            if row_ix < state.header_rows.len() {
                state.header_rows.remove(row_ix);
            }
        }
        cx.notify();
    }

    pub(super) fn api_format_body_json(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let editor = match &self.docs[idx].kind {
            DocKind::ApiClient(state) => state.http_body.clone(),
            _ => return,
        };
        let raw = editor.read(cx).value().to_string();
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(val) => {
                if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                    editor.update(cx, |ed, cx| ed.set_value(pretty, window, cx));
                    self.status = "Formatted JSON body".into();
                }
            }
            Err(err) => self.report_error(format!("Invalid JSON body: {err}"), cx),
        }
        cx.notify();
    }

    pub(super) fn build_api_param_inputs(
        doc_id: usize,
        ep: &'static crate::api_client::BioEndpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<Entity<InputState>>, Vec<Subscription>) {
        let mut inputs = Vec::with_capacity(ep.params.len());
        let mut subs = Vec::with_capacity(ep.params.len());
        for spec in ep.params {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(spec.label)
                    .default_value(spec.default.to_string())
            });
            subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.api_run(doc_id, cx),
                    _ => {}
                },
            ));
            inputs.push(input);
        }
        (inputs, subs)
    }

    pub(super) fn api_select_endpoint(
        &mut self,
        doc_id: usize,
        endpoint_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ep) = crate::api_client::ENDPOINTS.get(endpoint_index) else {
            return;
        };
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let (param_inputs, param_subs) = Self::build_api_param_inputs(doc_id, ep, window, cx);
        let var_input = match &self.docs[idx].kind {
            DocKind::ApiClient(state) => state.var_input.clone(),
            _ => return,
        };
        var_input.update(cx, |input, cx| input.set_value(ep.default_var, window, cx));
        if let DocKind::ApiClient(state) = &mut self.docs[idx].kind {
            state.service = ep.service;
            state.endpoint_index = endpoint_index;
            state.param_inputs = param_inputs;
            let mut subs = param_subs;
            for entity in [&state.var_input, &state.http_url] {
                subs.push(cx.subscribe_in(
                    entity,
                    window,
                    move |this, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => this.api_run(doc_id, cx),
                        _ => {}
                    },
                ));
            }
            for (k, v) in &state.header_rows {
                for entity in [k, v] {
                    subs.push(cx.subscribe_in(entity, window, |_, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    }));
                }
            }
            subs.push(cx.subscribe_in(
                &state.http_body,
                window,
                |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ));
            state._subs = subs;
        }
        cx.notify();
    }

    pub(super) fn api_generated_code(&self, state: &ApiClientState, cx: &App) -> String {
        let assign_var = state.var_input.read(cx).value().to_string();
        match state.mode {
            ApiClientMode::BioDb => {
                let ep = &crate::api_client::ENDPOINTS[state.endpoint_index];
                let values: Vec<String> = state
                    .param_inputs
                    .iter()
                    .map(|input| input.read(cx).value().to_string())
                    .collect();
                crate::api_client::build_bio_code(ep, &values, &assign_var)
            }
            ApiClientMode::RawHttp => {
                let url = state.http_url.read(cx).value().to_string();
                let pairs: Vec<(String, String)> = state
                    .header_rows
                    .iter()
                    .map(|(k, v)| (k.read(cx).value().to_string(), v.read(cx).value().to_string()))
                    .collect();
                let body = state.http_body.read(cx).value().to_string();
                crate::api_client::build_http_code_from_pairs(
                    state.http_method,
                    &url,
                    &pairs,
                    &body,
                    &assign_var,
                )
            }
        }
    }

    pub(super) fn api_run(&mut self, doc_id: usize, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let (code, label) = match &self.docs[idx].kind {
            DocKind::ApiClient(state) => {
                let code = self.api_generated_code(state, cx);
                let label = match state.mode {
                    ApiClientMode::BioDb => {
                        let ep = &crate::api_client::ENDPOINTS[state.endpoint_index];
                        format!("{} · {}", ep.service, ep.builtin)
                    }
                    ApiClientMode::RawHttp => {
                        format!("HTTP {}", state.http_method.label())
                    }
                };
                (code, label)
            }
            _ => return,
        };
        if code.trim().is_empty() {
            return;
        }
        if let DocKind::ApiClient(state) = &mut self.docs[idx].kind {
            state.response = Some(ApiResponseState {
                ok: true,
                status_badge: "SENDING…".to_string(),
                elapsed: String::new(),
                size_label: String::new(),
                raw_output: String::new(),
                pretty_output: String::new(),
                error: None,
                table: None,
                pending_table: None,
            });
        }
        for (i, line) in code.lines().enumerate() {
            let prompt = if i == 0 { "bl> " } else { "  + " };
            self.push_line(&format!("{prompt}{line}"), LineKind::Input);
        }
        self.active_api_doc = Some(doc_id);
        self.last_run_was_script = false;
        self.start(
            crate::run_history::RunKind::Action,
            label,
            code,
            None,
            true,
            0,
            cx,
        );
    }

    pub(super) fn api_insert_script(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let (code, stem) = match &self.docs[idx].kind {
            DocKind::ApiClient(state) => {
                let code = self.api_generated_code(state, cx);
                let stem = match state.mode {
                    ApiClientMode::BioDb => {
                        crate::api_client::ENDPOINTS[state.endpoint_index].builtin.to_string()
                    }
                    ApiClientMode::RawHttp => "http_request".to_string(),
                };
                (code, stem)
            }
            _ => return,
        };
        self.add_script(None, &format!("{stem}.bl"), &format!("{code}\n"), window, cx);
        self.status = format!("Created {stem}.bl from Bio API Client").into();
        cx.notify();
    }

    pub(super) fn render_api_client(
        &self,
        doc_id: usize,
        state: &ApiClientState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let border = theme.border;
        let muted = theme.muted_foreground;
        let muted_bg = theme.muted;
        let title_bg = theme.title_bar;
        let primary = theme.primary;
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();

        let code = self.api_generated_code(state, cx);
        let code_copy = code.clone();
        let running = self.running;
        let mode = state.mode;
        let req_tab = state.req_tab;
        let resp_tab = state.resp_tab;
        let current_service = state.service;
        let current_ep_idx = state.endpoint_index;
        let ep = &crate::api_client::ENDPOINTS[current_ep_idx];

        let service_buttons: Vec<_> = crate::api_client::SERVICES
            .iter()
            .enumerate()
            .map(|(i, &svc)| {
                let is_active = svc == current_service;
                let first_ep = crate::api_client::endpoints_for(svc)
                    .first()
                    .map(|(idx, _)| *idx)
                    .unwrap_or(0);
                let btn = Button::new(("api-svc", doc_id * 100 + i))
                    .small()
                    .compact()
                    .label(svc);
                let btn = if is_active { btn.primary() } else { btn.ghost() };
                btn.on_click(cx.listener(move |this, _, window, cx| {
                    this.api_select_endpoint(doc_id, first_ep, window, cx)
                }))
            })
            .collect();

        let endpoint_buttons: Vec<_> = crate::api_client::endpoints_for(current_service)
            .into_iter()
            .map(|(idx, item)| {
                let is_active = idx == current_ep_idx;
                let btn = Button::new(("api-ep", doc_id * 1000 + idx))
                    .small()
                    .compact()
                    .label(item.title)
                    .tooltip(item.description);
                let btn = if is_active { btn.primary() } else { btn.ghost() };
                btn.on_click(cx.listener(move |this, _, window, cx| {
                    this.api_select_endpoint(doc_id, idx, window, cx)
                }))
            })
            .collect();

        let param_rows: Vec<_> = ep
            .params
            .iter()
            .enumerate()
            .filter_map(|(ix, spec)| {
                let input = state.param_inputs.get(ix)?.clone();
                let kind_tag = match spec.kind {
                    crate::api_client::ParamKind::Text => "str",
                    crate::api_client::ParamKind::Int => "int",
                    crate::api_client::ParamKind::StringList => "list",
                };
                let label = if spec.optional {
                    format!("{} (optional)", spec.label)
                } else {
                    spec.label.to_string()
                };
                Some(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(180.))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child(label),
                        )
                        .child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(muted_bg)
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(muted)
                                .child(kind_tag),
                        )
                        .child(div().flex_1().child(Input::new(&input).small())),
                )
            })
            .collect();

        let header_rows: Vec<_> = state
            .header_rows
            .iter()
            .enumerate()
            .map(|(row_ix, (k, v))| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(180.)).child(Input::new(k).small()))
                    .child(div().flex_1().child(Input::new(v).small()))
                    .child(
                        Button::new(("api-hdr-del", doc_id * 1000 + row_ix))
                            .small()
                            .ghost()
                            .label("×")
                            .tooltip("Remove header")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.api_remove_header(doc_id, row_ix, cx)
                            })),
                    )
            })
            .collect();
        let header_count = state.header_rows.len();

        let http_method = state.http_method;
        let http_url = state.http_url.clone();
        let http_body = state.http_body.clone();
        let var_input = state.var_input.clone();

        // Request sub-tabs (Postman-style: Params | Headers | Body | BioLang Source)
        let req_tabs: Vec<_> = [
            (ApiReqTab::Params, "Params".to_string()),
            (ApiReqTab::Headers, format!("Headers ({header_count})")),
            (ApiReqTab::Body, "Body".to_string()),
            (ApiReqTab::Source, "BioLang Source".to_string()),
        ]
        .into_iter()
        .enumerate()
        .map(|(ix, (tab, label))| {
            let btn = Button::new(("api-req-tab", doc_id * 10 + ix))
                .small()
                .compact()
                .label(label);
            let btn = if req_tab == tab {
                btn.primary()
            } else {
                btn.ghost()
            };
            btn.on_click(cx.listener(move |this, _, _, cx| {
                if let Some(idx) = this.doc_index(doc_id) {
                    if let DocKind::ApiClient(s) = &mut this.docs[idx].kind {
                        s.req_tab = tab;
                        cx.notify();
                    }
                }
            }))
        })
        .collect();

        let request_pane = v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .children(req_tabs)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(crate::api_client::env_status_line()),
                    ),
            )
            .child(
                div()
                    .id(("api-req-body", doc_id))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(match req_tab {
                        ApiReqTab::Params => v_flex()
                            .gap_2()
                            .when(mode == ApiClientMode::BioDb, |col| {
                                col.child(h_flex().flex_wrap().gap_1().children(service_buttons))
                                    .child(h_flex().flex_wrap().gap_1().children(endpoint_buttons))
                                    .child(
                                        v_flex()
                                            .p_2()
                                            .gap_2()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(border)
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                            .child(ep.title),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(muted_bg)
                                                            .font_family(mono.clone())
                                                            .text_xs()
                                                            .text_color(muted)
                                                            .child(ep.builtin),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_xs()
                                                            .text_color(muted)
                                                            .child(ep.description),
                                                    ),
                                            )
                                            .when(param_rows.is_empty(), |card| {
                                                card.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .child("No parameters required — click ▶ Send."),
                                                )
                                            })
                                            .children(param_rows),
                                    )
                            })
                            .when(mode == ApiClientMode::RawHttp, |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("Enter the target URL in the request bar above. Use the Headers and Body tabs for HTTP headers and POST JSON payloads, or switch to BioLang Source to inspect/export the generated call."),
                                )
                            })
                            .into_any_element(),
                        ApiReqTab::Headers => v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("HTTP Request Headers (used in Raw HTTP mode)"),
                                    )
                                    .child(
                                        Button::new(("api-hdr-add", doc_id))
                                            .small()
                                            .ghost()
                                            .label("+ Add Header")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.api_add_header(doc_id, window, cx)
                                            })),
                                    ),
                            )
                            .children(header_rows)
                            .into_any_element(),
                        ApiReqTab::Body => v_flex()
                            .gap_2()
                            .h(px(170.))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("Raw JSON / Text Payload (sent on HTTP POST)"),
                                    )
                                    .child(
                                        Button::new(("api-fmt-json", doc_id))
                                            .small()
                                            .ghost()
                                            .label("Format JSON")
                                            .tooltip("Pretty-print JSON request body")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.api_format_body_json(doc_id, window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .child(Editor::new(&http_body).h_full().bordered(false)),
                            )
                            .into_any_element(),
                        ApiReqTab::Source => v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("Reproducible BioLang code generated from this request"),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        Button::new(("api-copy", doc_id))
                                            .small()
                                            .ghost()
                                            .label("Copy Code")
                                            .tooltip("Copy BioLang code to clipboard")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui_kit::ClipboardItem::new_string(
                                                        code_copy.clone(),
                                                    ),
                                                );
                                                this.status = "Copied BioLang API snippet".into();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new(("api-insert", doc_id))
                                            .small()
                                            .primary()
                                            .label("Open as Script (.bl)")
                                            .tooltip("Open this BioLang snippet in a new script tab")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.api_insert_script(doc_id, window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .p_3()
                                    .rounded_sm()
                                    .bg(bg)
                                    .border_1()
                                    .border_color(border)
                                    .font_family(mono.clone())
                                    .text_sm()
                                    .child(code),
                            )
                            .into_any_element(),
                    }),
            );

        // Response pane (Postman-style: Status + Time + Size + Table/Pretty/Raw)
        let response_pane = match &state.response {
            None => v_flex()
                .size_full()
                .child(panel_heading("Response", cx))
                .child(
                    div()
                        .flex_1()
                        .p_4()
                        .text_sm()
                        .text_color(muted)
                        .child("Click ▶ Send to execute this request. Tabular results appear in Table view; JSON and record responses appear formatted in Pretty / Raw views."),
                )
                .into_any_element(),
            Some(resp) => {
                let badge_color = if resp.ok { primary } else { danger };
                let has_table = resp.table.is_some();
                let resp_tabs: Vec<_> = [
                    (ApiRespTab::Table, if has_table { "Table ✓" } else { "Table" }),
                    (ApiRespTab::Pretty, "Pretty"),
                    (ApiRespTab::Raw, "Raw"),
                ]
                .into_iter()
                .enumerate()
                .map(|(ix, (tab, label))| {
                    let btn = Button::new(("api-resp-tab", doc_id * 10 + ix))
                        .small()
                        .compact()
                        .label(label);
                    let btn = if resp_tab == tab {
                        btn.primary()
                    } else {
                        btn.ghost()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(idx) = this.doc_index(doc_id) {
                            if let DocKind::ApiClient(s) = &mut this.docs[idx].kind {
                                s.resp_tab = tab;
                                cx.notify();
                            }
                        }
                    }))
                })
                .collect();

                let copy_payload = if let Some(err) = &resp.error {
                    err.clone()
                } else if resp_tab == ApiRespTab::Pretty && !resp.pretty_output.is_empty() {
                    resp.pretty_output.clone()
                } else {
                    resp.raw_output.clone()
                };

                let resp_body = if let Some(err) = &resp.error {
                    div()
                        .id(("api-resp-err", doc_id))
                        .size_full()
                        .overflow_y_scroll()
                        .p_3()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(danger)
                        .child(err.clone())
                        .into_any_element()
                } else {
                    match resp_tab {
                        ApiRespTab::Table => match &resp.table {
                            Some(pane) => DataTable::new(&pane.state)
                                .stripe(true)
                                .into_any_element(),
                            None => div()
                                .p_3()
                                .text_xs()
                                .text_color(muted)
                                .child("This response is not a table — switch to Pretty or Raw to inspect it.")
                                .into_any_element(),
                        },
                        ApiRespTab::Pretty => div()
                            .id(("api-resp-pretty", doc_id))
                            .size_full()
                            .overflow_y_scroll()
                            .p_3()
                            .font_family(mono.clone())
                            .text_xs()
                            .child(if resp.pretty_output.is_empty() {
                                resp.raw_output.clone()
                            } else {
                                resp.pretty_output.clone()
                            })
                            .into_any_element(),
                        ApiRespTab::Raw => div()
                            .id(("api-resp-raw", doc_id))
                            .size_full()
                            .overflow_y_scroll()
                            .p_3()
                            .font_family(mono.clone())
                            .text_xs()
                            .child(resp.raw_output.clone())
                            .into_any_element(),
                    }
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
                            .border_color(border)
                            .bg(title_bg)
                            .children(resp_tabs)
                            .child(div().flex_1())
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .bg(badge_color.opacity(0.18))
                                    .text_xs()
                                    .font_family(mono.clone())
                                    .text_color(badge_color)
                                    .child(resp.status_badge.clone()),
                            )
                            .when(!resp.elapsed.is_empty(), |bar| {
                                bar.child(
                                    div()
                                        .text_xs()
                                        .font_family(mono.clone())
                                        .text_color(muted)
                                        .child(resp.elapsed.clone()),
                                )
                            })
                            .when(!resp.size_label.is_empty(), |bar| {
                                bar.child(
                                    div()
                                        .text_xs()
                                        .font_family(mono.clone())
                                        .text_color(muted)
                                        .child(resp.size_label.clone()),
                                )
                            })
                            .child(
                                Button::new(("api-resp-copy", doc_id))
                                    .small()
                                    .ghost()
                                    .label("Copy")
                                    .tooltip("Copy response output to clipboard")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(
                                            gpui_kit::ClipboardItem::new_string(
                                                copy_payload.clone(),
                                            ),
                                        );
                                        this.status = "Response copied to clipboard".into();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(resp_body))
                    .into_any_element()
            }
        };

        v_flex()
            .size_full()
            .child(
                // Top Postman-style Request Bar
                h_flex()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(title_bg)
                    .child({
                        let btn = Button::new(("api-mode-bio", doc_id))
                            .small()
                            .compact()
                            .label("Bio DB")
                            .tooltip("Query BioLang's typed bioinformatics database clients");
                        let btn = if mode == ApiClientMode::BioDb {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(idx) = this.doc_index(doc_id) {
                                if let DocKind::ApiClient(s) = &mut this.docs[idx].kind {
                                    s.mode = ApiClientMode::BioDb;
                                    cx.notify();
                                }
                            }
                        }))
                    })
                    .child({
                        let btn = Button::new(("api-mode-http", doc_id))
                            .small()
                            .compact()
                            .label("HTTP")
                            .tooltip("Send raw HTTP GET/POST requests via http_get / http_post");
                        let btn = if mode == ApiClientMode::RawHttp {
                            btn.primary()
                        } else {
                            btn.ghost()
                        };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(idx) = this.doc_index(doc_id) {
                                if let DocKind::ApiClient(s) = &mut this.docs[idx].kind {
                                    s.mode = ApiClientMode::RawHttp;
                                    cx.notify();
                                }
                            }
                        }))
                    })
                    .when(mode == ApiClientMode::RawHttp, |bar| {
                        bar.child(
                            Button::new(("api-http-method", doc_id))
                                .small()
                                .compact()
                                .secondary()
                                .label(http_method.label())
                                .tooltip("Toggle HTTP method between GET and POST")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(idx) = this.doc_index(doc_id) {
                                        if let DocKind::ApiClient(s) = &mut this.docs[idx].kind {
                                            s.http_method = s.http_method.toggle();
                                            cx.notify();
                                        }
                                    }
                                })),
                        )
                        .child(div().flex_1().child(Input::new(&http_url).small()))
                    })
                    .when(mode == ApiClientMode::BioDb, |bar| {
                        bar.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(bg)
                                .border_1()
                                .border_color(border)
                                .font_family(mono.clone())
                                .text_xs()
                                .child(format!("{} · {}()", ep.service, ep.builtin)),
                        )
                    })
                    .child(div().text_xs().text_color(muted).child("as"))
                    .child(div().w(px(110.)).child(Input::new(&var_input).small()))
                    .child(
                        Button::new(("api-run", doc_id))
                            .small()
                            .primary()
                            .loading(running && self.active_api_doc == Some(doc_id))
                            .disabled(running)
                            .label("▶ Send")
                            .tooltip("Execute request in BioLang session and show response below")
                            .on_click(cx.listener(move |this, _, _, cx| this.api_run(doc_id, cx))),
                    )
                    .child(
                        Button::new(("api-clear-cache", doc_id))
                            .small()
                            .ghost()
                            .label("Clear Cache")
                            .tooltip("Clear cached disk responses from ~/.biolang/cache/apis")
                            .on_click(cx.listener(|this, _, _, cx| {
                                match crate::api_client::clear_disk_cache() {
                                    Ok(n) => {
                                        this.status =
                                            format!("Cleared {n} cached API response(s)").into();
                                    }
                                    Err(err) => {
                                        this.report_error(format!("Cannot clear cache: {err}"), cx);
                                        return;
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    v_resizable(("api-split", doc_id))
                        .child(resizable_panel().size(px(290.)).child(request_pane))
                        .child(resizable_panel().child(response_pane)),
                ),
            )
    }

}
