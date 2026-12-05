// Release builds open cleanly as a GUI application without a console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;

use std::path::PathBuf;

use bl_core::value::MeasureLevel;
use engine::{AnalysisKind, OutputItem, OutputTab, OutputTable, PublicHealthDataset};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::{
    h_flex, h_resizable, resizable_panel, v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
    Theme, ThemeMode,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, px, size, App, AppContext as _, Bounds, ClipboardItem,
    Context, Entity, FocusHandle, Hsla, InteractiveElement as _, IntoElement, KeyBinding, Menu,
    MenuItem, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, WindowBounds,
    WindowOptions,
};

const DATA_PREVIEW_LIMIT: usize = 250;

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

gpui_kit::actions!(
    epi,
    [
        OpenDataset,
        LoadSampleCohort,
        SaveScript,
        ViewData,
        ViewVariables,
        ToggleLabels,
        AnalyzeTable1,
        AnalyzeDescriptives,
        AnalyzeTwoByTwo,
        AnalyzeMantelHaenszel,
        AnalyzeDiagnostic,
        AnalyzeSurveyMean,
        ClearOutputs,
        ThemeLight,
        ThemeDark,
        ThemeSystem,
        ShowAbout,
        Quit
    ]
);

fn keybindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(primary!("o"), OpenDataset, None),
        KeyBinding::new(primary!("s"), SaveScript, None),
        KeyBinding::new(primary!("q"), Quit, None),
    ]
}

fn menus() -> Vec<Menu> {
    let menu = |name: &'static str, items: Vec<MenuItem>| Menu {
        name: name.into(),
        items,
        disabled: false,
    };
    vec![
        menu(
            "File",
            vec![
                MenuItem::action("Open Dataset (.sav, .dta, .csv)…", OpenDataset),
                MenuItem::action("Load Sample Cohort", LoadSampleCohort),
                MenuItem::separator(),
                MenuItem::action("Save Reproducible Script (.bl)…", SaveScript),
                MenuItem::separator(),
                MenuItem::action("Exit", Quit),
            ],
        ),
        menu(
            "Data",
            vec![
                MenuItem::action("Data View", ViewData),
                MenuItem::action("Variable View (Dictionary)", ViewVariables),
                MenuItem::separator(),
                MenuItem::action("Toggle Value Labels", ToggleLabels),
            ],
        ),
        menu(
            "Analyze",
            vec![
                MenuItem::action("Table 1 (Baseline Characteristics)", AnalyzeTable1),
                MenuItem::action("Descriptives & Codebook", AnalyzeDescriptives),
                MenuItem::separator(),
                MenuItem::action("2×2 Risk & Odds (OR / RR / AR)", AnalyzeTwoByTwo),
                MenuItem::action("Mantel-Haenszel (Stratified OR)", AnalyzeMantelHaenszel),
                MenuItem::action("Diagnostic Accuracy", AnalyzeDiagnostic),
                MenuItem::action("Survey Weighted Mean", AnalyzeSurveyMean),
            ],
        ),
        menu(
            "Output",
            vec![MenuItem::action("Clear Output Viewer", ClearOutputs)],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Light Theme", ThemeLight),
                MenuItem::action("Dark Theme", ThemeDark),
                MenuItem::action("Match System Theme", ThemeSystem),
            ],
        ),
        menu("Help", vec![MenuItem::action("About BioLang Epi", ShowAbout)]),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ViewTab {
    #[default]
    Data,
    Variables,
}

struct EpiApp {
    focus: FocusHandle,
    menu_bar: Entity<AppMenuBar>,
    dataset: PublicHealthDataset,
    view_tab: ViewTab,
    selected_var_ix: usize,
    var_label_input: Entity<InputState>,
    var_missing_input: Entity<InputState>,
    var_values_input: Entity<InputState>,
    var_measure: MeasureLevel,
    active_analysis: Option<AnalysisKind>,
    col_a: String,
    col_b: String,
    col_c: String,
    outputs: Vec<OutputItem>,
    selected_output: usize,
    output_tab: OutputTab,
    next_output_id: usize,
    loading: bool,
    load_gen: u64,
    show_about: bool,
    last_error: Option<SharedString>,
    status: SharedString,
}

impl EpiApp {
    fn new(initial_file: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dataset = PublicHealthDataset::sample_cohort();
        let var_label_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Variable label (e.g. Systolic BP (mmHg))")
        });
        let var_missing_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("e.g. 99, 998..999, Refused")
        });
        let var_values_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("e.g. 1=Male; 2=Female; 9=Refused")
        });

        let initial_desc = engine::run_descriptives(&dataset, 1);
        let initial_t1 = engine::run_table1(&dataset, "arm", 2);

        let mut app = Self {
            focus: cx.focus_handle(),
            menu_bar: AppMenuBar::new(cx),
            dataset,
            view_tab: ViewTab::Data,
            selected_var_ix: 1,
            var_label_input,
            var_missing_input,
            var_values_input,
            var_measure: MeasureLevel::Nominal,
            active_analysis: None,
            col_a: "arm".into(),
            col_b: "outcome".into(),
            col_c: "stratum".into(),
            outputs: vec![initial_desc, initial_t1],
            selected_output: 1,
            output_tab: OutputTab::Tables,
            next_output_id: 3,
            loading: false,
            load_gen: 0,
            show_about: false,
            last_error: None,
            status: "Ready — Sample District Hypertension Cohort loaded (n=40)".into(),
        };
        app.sync_var_editor(window, cx);
        if let Some(path) = initial_file {
            app.load_dataset_path(path, window, cx);
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = msg.into();
        cx.notify();
    }

    fn report_error(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let s: SharedString = msg.into().into();
        self.status = s.clone();
        self.last_error = Some(s);
        cx.notify();
    }

    fn sync_var_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.dataset.variable_rows();
        if rows.is_empty() {
            return;
        }
        if self.selected_var_ix >= rows.len() {
            self.selected_var_ix = 0;
        }
        let row = &rows[self.selected_var_ix];
        self.var_measure = row.measure;
        let lbl = row.label.clone();
        let mv = row.missing_spec.clone();
        let vl = row.value_labels.clone();
        self.var_label_input
            .update(cx, |s, cx| s.set_value(lbl, window, cx));
        self.var_missing_input
            .update(cx, |s, cx| s.set_value(mv, window, cx));
        self.var_values_input
            .update(cx, |s, cx| s.set_value(vl, window, cx));
    }

    fn pick_default_columns(&mut self, kind: AnalysisKind) {
        let cols = &self.dataset.table.columns;
        if cols.is_empty() {
            return;
        }
        let find_or = |candidates: &[&str], fallback_ix: usize| -> String {
            for &c in candidates {
                if let Some(found) = cols.iter().find(|k| k.eq_ignore_ascii_case(c)) {
                    return found.clone();
                }
            }
            cols.get(fallback_ix)
                .or_else(|| cols.first())
                .cloned()
                .unwrap_or_default()
        };
        match kind {
            AnalysisKind::Table1 => {
                self.col_a = find_or(&["arm", "group", "treatment", "sex", "case"], 0);
            }
            AnalysisKind::TwoByTwo | AnalysisKind::Diagnostic => {
                self.col_a = find_or(&["arm", "exposure", "exposed", "test", "vaccinated"], 0);
                self.col_b = find_or(&["outcome", "event", "disease", "case", "gold"], 1);
            }
            AnalysisKind::MantelHaenszel => {
                self.col_a = find_or(&["arm", "exposure", "exposed"], 0);
                self.col_b = find_or(&["outcome", "event", "disease"], 1);
                self.col_c = find_or(&["stratum", "site", "clinic", "sex", "dept"], 2);
            }
            AnalysisKind::SurveyMean => {
                self.col_a = find_or(&["sbp", "age", "bmi", "value"], 0);
                self.col_b = find_or(&["weight", "weights", "w", "wt"], 1);
            }
            AnalysisKind::Descriptives => {}
        }
    }

    fn push_output(&mut self, item: OutputItem) {
        self.outputs.push(item);
        self.selected_output = self.outputs.len().saturating_sub(1);
        self.output_tab = OutputTab::Tables;
    }

    fn open_dataset_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open SPSS (.sav/.zsav), Stata (.dta), CSV, or TSV dataset".into()),
        });
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = cx.update(|window, cx| {
                    if let Some(this) = weak.upgrade() {
                        this.update(cx, |this, cx| this.load_dataset_path(path, window, cx));
                    }
                });
            })
            .detach();
    }

    fn load_dataset_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.load_gen = self.load_gen.wrapping_add(1);
        let gen = self.load_gen;
        let display = path.display().to_string();
        self.status = format!("Loading dataset {display}…").into();
        cx.notify();

        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { PublicHealthDataset::load_from_path(&path) })
                    .await;
                let _ = cx.update(|window, cx| {
                    let Some(this) = weak.upgrade() else { return };
                    this.update(cx, |this, cx| {
                        if this.load_gen != gen {
                            return;
                        }
                        this.loading = false;
                        match res {
                            Ok(ds) => {
                                let name = ds.name.clone();
                                let nrows = ds.table.num_rows();
                                let ncols = ds.table.num_cols();
                                this.dataset = ds;
                                this.selected_var_ix = 0;
                                this.active_analysis = None;
                                this.last_error = None;
                                this.sync_var_editor(window, cx);
                                let id = this.next_output_id;
                                this.next_output_id += 1;
                                let desc = engine::run_descriptives(&this.dataset, id);
                                this.push_output(desc);
                                this.set_status(
                                    format!("Loaded {name} ({nrows} rows × {ncols} cols)"),
                                    cx,
                                );
                            }
                            Err(err) => this.report_error(err, cx),
                        }
                    });
                });
            })
            .detach();
    }

    fn load_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dataset = PublicHealthDataset::sample_cohort();
        self.selected_var_ix = 1;
        self.active_analysis = None;
        self.last_error = None;
        self.sync_var_editor(window, cx);
        let id = self.next_output_id;
        self.next_output_id += 1;
        let desc = engine::run_descriptives(&self.dataset, id);
        self.push_output(desc);
        self.set_status("Loaded built-in District Hypertension Cohort (n=40)", cx);
    }

    fn save_script_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self
            .dataset
            .source_path
            .as_deref()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let script = self.dataset.full_biolang_script(&self.outputs);
        let receiver = cx.prompt_for_new_path(&dir, Some("public_health_analysis.bl"));
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(dest))) = receiver.await else {
                    return;
                };
                let write_res = std::fs::write(&dest, script);
                let _ = cx.update(|_, cx| {
                    if let Some(this) = weak.upgrade() {
                        this.update(cx, |this, cx| match write_res {
                            Ok(()) => this.set_status(
                                format!("Saved reproducible BioLang script to {}", dest.display()),
                                cx,
                            ),
                            Err(e) => this.report_error(format!("Cannot save script: {e}"), cx),
                        });
                    }
                });
            })
            .detach();
    }

    fn select_analysis(&mut self, kind: AnalysisKind, cx: &mut Context<Self>) {
        if kind == AnalysisKind::Descriptives {
            self.active_analysis = None;
            let id = self.next_output_id;
            self.next_output_id += 1;
            let item = engine::run_descriptives(&self.dataset, id);
            self.push_output(item);
            self.set_status("Ran Descriptives & Codebook", cx);
            return;
        }
        self.active_analysis = Some(kind);
        self.pick_default_columns(kind);
        cx.notify();
    }

    fn run_active_analysis(&mut self, cx: &mut Context<Self>) {
        let Some(kind) = self.active_analysis else {
            return;
        };
        let id = self.next_output_id;
        self.next_output_id += 1;
        let item = match kind {
            AnalysisKind::Descriptives => engine::run_descriptives(&self.dataset, id),
            AnalysisKind::Table1 => engine::run_table1(&self.dataset, &self.col_a, id),
            AnalysisKind::TwoByTwo => {
                engine::run_two_by_two(&self.dataset, &self.col_a, &self.col_b, id)
            }
            AnalysisKind::MantelHaenszel => engine::run_mantel_haenszel(
                &self.dataset,
                &self.col_a,
                &self.col_b,
                &self.col_c,
                id,
            ),
            AnalysisKind::Diagnostic => {
                engine::run_diagnostic(&self.dataset, &self.col_a, &self.col_b, id)
            }
            AnalysisKind::SurveyMean => {
                engine::run_survey_mean(&self.dataset, &self.col_a, &self.col_b, id)
            }
        };
        if let Some(err) = &item.error {
            self.report_error(err.clone(), cx);
        } else {
            self.last_error = None;
            self.set_status(format!("Completed {}", item.title), cx);
        }
        self.push_output(item);
        cx.notify();
    }

    fn apply_variable_edit(&mut self, cx: &mut Context<Self>) {
        let Some(col_name) = self
            .dataset
            .table
            .columns
            .get(self.selected_var_ix)
            .cloned()
        else {
            return;
        };
        let label = self.var_label_input.read(cx).value().to_string();
        let missing = self.var_missing_input.read(cx).value().to_string();
        let vlabels = self.var_values_input.read(cx).value().to_string();
        let measure = self.var_measure;
        match self
            .dataset
            .apply_variable_edit(&col_name, &label, measure, &missing, &vlabels)
        {
            Ok(()) => {
                self.last_error = None;
                self.set_status(
                    format!("Updated dictionary for '{col_name}' (re-run analyses to refresh)"),
                    cx,
                );
            }
            Err(err) => self.report_error(err, cx),
        }
    }

    // ---- Rendering -------------------------------------------------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let script_copy = self.dataset.full_biolang_script(&self.outputs);
        h_flex()
            .h(px(36.))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar)
            .child(self.menu_bar.clone())
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .text_sm()
                    .truncate()
                    .child(format!("BioLang Epi — {}", self.dataset.name)),
            )
            .child(
                Button::new("epi-copy-script")
                    .compact()
                    .ghost()
                    .label("Copy .bl")
                    .tooltip("Copy the complete reproducible BioLang script to clipboard")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(script_copy.clone()));
                        this.set_status("Copied complete BioLang script to clipboard", cx);
                    })),
            )
            .child(
                Button::new("epi-save-script")
                    .compact()
                    .primary()
                    .label("Export .bl…")
                    .tooltip("Save dataset loader, Variable View edits, and analyses as a runnable .bl script")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_script_dialog(window, cx)
                    })),
            )
    }

    fn render_action_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let show_labels = self.dataset.show_value_labels;
        let view_tab = self.view_tab;
        let active_analysis = self.active_analysis;

        h_flex()
            .px_3()
            .py_1()
            .gap_1()
            .flex_wrap()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(
                Button::new("epi-open-file")
                    .compact()
                    .primary()
                    .label(if self.loading {
                        "Loading…"
                    } else {
                        "Open .sav/.dta/.csv…"
                    })
                    .disabled(self.loading)
                    .tooltip("Open an SPSS (.sav/.zsav), Stata (.dta), CSV, or TSV dataset")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_dataset_dialog(window, cx)
                    })),
            )
            .child(
                Button::new("epi-sample")
                    .compact()
                    .ghost()
                    .label("Sample Cohort")
                    .tooltip("Load built-in 40-patient cohort with value labels & missing codes")
                    .on_click(cx.listener(|this, _, window, cx| this.load_sample(window, cx))),
            )
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(cx.theme().border))
            .child(
                Button::new("epi-tab-data")
                    .compact()
                    .map(|b| if view_tab == ViewTab::Data { b.primary() } else { b.ghost() })
                    .label("Data View")
                    .tooltip("Inspect dataset rows with optional decoded value labels")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view_tab = ViewTab::Data;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("epi-tab-vars")
                    .compact()
                    .map(|b| {
                        if view_tab == ViewTab::Variables {
                            b.primary()
                        } else {
                            b.ghost()
                        }
                    })
                    .label("Variable View")
                    .tooltip("Edit variable labels, measurement levels, missing codes, and value labels")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.view_tab = ViewTab::Variables;
                        this.sync_var_editor(window, cx);
                        cx.notify();
                    })),
            )
            .when(view_tab == ViewTab::Data, |bar| {
                bar.child(
                    Button::new("epi-toggle-labels")
                        .compact()
                        .ghost()
                        .label(if show_labels {
                            "Labels: Shown"
                        } else {
                            "Labels: Raw Codes"
                        })
                        .tooltip("Toggle SPSS-style value label display (e.g. 'Male' vs '1')")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dataset.show_value_labels = !this.dataset.show_value_labels;
                            cx.notify();
                        })),
                )
            })
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(cx.theme().border))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .mr_1()
                    .child("Analyze:"),
            )
            .children(
                [
                    AnalysisKind::Table1,
                    AnalysisKind::Descriptives,
                    AnalysisKind::TwoByTwo,
                    AnalysisKind::MantelHaenszel,
                    AnalysisKind::Diagnostic,
                    AnalysisKind::SurveyMean,
                ]
                .into_iter()
                .map(|kind| {
                    let selected = active_analysis == Some(kind);
                    Button::new(format!("epi-analyze-{}", kind.label()))
                        .compact()
                        .map(|b| if selected { b.primary() } else { b.ghost() })
                        .label(kind.label())
                        .tooltip(kind.description())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_analysis(kind, cx)
                        }))
                }),
            )
    }

    fn render_left_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let subtitle = match self.dataset.dataset_label() {
            Some(lbl) => format!(
                "{} — {lbl} ({} rows × {} cols)",
                self.dataset.name,
                self.dataset.table.num_rows(),
                self.dataset.table.num_cols()
            ),
            None => format!(
                "{} ({} rows × {} cols)",
                self.dataset.name,
                self.dataset.table.num_rows(),
                self.dataset.table.num_cols()
            ),
        };

        v_flex()
            .size_full()
            .min_h_0()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(subtitle),
            )
            .when_some(self.active_analysis, |pane, kind| {
                pane.child(self.render_analyze_config(kind, cx))
            })
            .child(div().flex_1().min_h_0().child(match self.view_tab {
                ViewTab::Data => self.render_data_view(cx).into_any_element(),
                ViewTab::Variables => self.render_variable_view(cx).into_any_element(),
            }))
    }

    fn render_analyze_config(&self, kind: AnalysisKind, cx: &mut Context<Self>) -> impl IntoElement {
        let cols = &self.dataset.table.columns;
        let (label_a, label_b, label_c): (&str, Option<&str>, Option<&str>) = match kind {
            AnalysisKind::Table1 => ("Stratify by group:", None, None),
            AnalysisKind::TwoByTwo => ("Exposure (2-level):", Some("Outcome (2-level):"), None),
            AnalysisKind::MantelHaenszel => (
                "Exposure (2-level):",
                Some("Outcome (2-level):"),
                Some("Stratum:"),
            ),
            AnalysisKind::Diagnostic => {
                ("Test result (2-level):", Some("Gold standard (2-level):"), None)
            }
            AnalysisKind::SurveyMean => ("Numeric variable:", Some("Survey weight:"), None),
            AnalysisKind::Descriptives => ("", None, None),
        };

        let render_picker = |id_prefix: &'static str,
                             title: &str,
                             current: &str,
                             slot: u8,
                             cx: &mut Context<Self>| {
            h_flex()
                .gap_1()
                .flex_wrap()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .w(px(140.))
                        .child(title.to_string()),
                )
                .children(cols.iter().map(|col| {
                    let is_sel = col == current;
                    let col_owned = col.clone();
                    Button::new(format!("{id_prefix}-{col}"))
                        .compact()
                        .map(|b| if is_sel { b.primary() } else { b.ghost() })
                        .label(col.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match slot {
                                0 => this.col_a = col_owned.clone(),
                                1 => this.col_b = col_owned.clone(),
                                _ => this.col_c = col_owned.clone(),
                            }
                            cx.notify();
                        }))
                }))
        };

        v_flex()
            .px_3()
            .py_2()
            .gap_1()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(format!("{} — {}", kind.label(), kind.description())),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("epi-run-analysis")
                                    .compact()
                                    .primary()
                                    .label("▶ Run Analysis")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_active_analysis(cx)
                                    })),
                            )
                            .child(
                                Button::new("epi-close-analysis")
                                    .compact()
                                    .ghost()
                                    .label("×")
                                    .tooltip("Close analysis configuration")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_analysis = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(render_picker("epi-col-a", label_a, &self.col_a, 0, cx))
            .when_some(label_b, |box_el, lbl| {
                box_el.child(render_picker("epi-col-b", lbl, &self.col_b, 1, cx))
            })
            .when_some(label_c, |box_el, lbl| {
                box_el.child(render_picker("epi-col-c", lbl, &self.col_c, 2, cx))
            })
    }

    fn render_data_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ds = &self.dataset;
        let total = ds.table.num_rows();
        let shown = total.min(DATA_PREVIEW_LIMIT);
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let header_bg = cx.theme().secondary;
        let warning_fg = cx.theme().warning;

        v_flex()
            .id("epi-data-scroll")
            .size_full()
            .overflow_scroll()
            .child(
                h_flex()
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .child(col_hdr("#", 44., border, muted))
                    .children(ds.table.columns.iter().map(|col| {
                        let lbl = ds
                            .table
                            .col_meta(col)
                            .and_then(|m| m.label.as_deref())
                            .unwrap_or("");
                        v_flex()
                            .w(px(128.))
                            .flex_shrink_0()
                            .px_2()
                            .py_1()
                            .border_r_1()
                            .border_color(border)
                            .child(div().text_xs().text_color(fg).truncate().child(col.clone()))
                            .when(!lbl.is_empty(), |cell| {
                                cell.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .truncate()
                                        .child(lbl.to_string()),
                                )
                            })
                    })),
            )
            .children((0..shown).map(|ri| {
                h_flex()
                    .border_b_1()
                    .border_color(border)
                    .child(col_cell((ri + 1).to_string(), 44., border, muted))
                    .children((0..ds.table.num_cols()).map(|ci| {
                        let (text, is_missing) = ds.format_data_cell(ri, ci);
                        col_cell(text, 128., border, if is_missing { warning_fg } else { fg })
                    }))
            }))
            .when(total > shown, |el| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_xs()
                        .text_color(muted)
                        .child(format!(
                            "Showing first {shown} of {total} rows in Data View (all {total} rows are used in every analysis)."
                        )),
                )
            })
    }

    fn render_variable_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.dataset.variable_rows();
        let selected_ix = self.selected_var_ix.min(rows.len().saturating_sub(1));
        let selected_name = rows
            .get(selected_ix)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let header_bg = cx.theme().secondary;
        let active_bg = cx.theme().accent;

        v_flex()
            .size_full()
            .min_h_0()
            .child(
                v_flex()
                    .id("epi-var-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .child(
                        h_flex()
                            .bg(header_bg)
                            .border_b_1()
                            .border_color(border)
                            .child(col_hdr("Variable", 110., border, muted))
                            .child(col_hdr("Type", 55., border, muted))
                            .child(col_hdr("Measure", 76., border, muted))
                            .child(col_hdr("Label", 180., border, muted))
                            .child(col_hdr("Valid / Miss", 84., border, muted))
                            .child(col_hdr("Missing Codes", 110., border, muted))
                            .child(col_hdr("Value Labels", 200., border, muted)),
                    )
                    .children(rows.into_iter().enumerate().map(|(ix, r)| {
                        let is_sel = ix == selected_ix;
                        h_flex()
                            .id(format!("epi-var-row-{ix}"))
                            .cursor_pointer()
                            .border_b_1()
                            .border_color(border)
                            .when(is_sel, |row| row.bg(active_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.selected_var_ix = ix;
                                this.sync_var_editor(window, cx);
                                cx.notify();
                            }))
                            .child(col_cell(r.name, 110., border, fg))
                            .child(col_cell(r.dtype, 55., border, muted))
                            .child(col_cell(r.measure.as_str().to_string(), 76., border, fg))
                            .child(col_cell(r.label, 180., border, fg))
                            .child(col_cell(
                                format!("{} / {}", r.n_valid, r.n_missing),
                                84.,
                                border,
                                muted,
                            ))
                            .child(col_cell(r.missing_spec, 110., border, fg))
                            .child(col_cell(r.value_labels, 200., border, muted))
                    })),
            )
            .child(
                v_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .bg(header_bg)
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(fg)
                                    .child(format!("Edit Variable Dictionary: {selected_name}")),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .mr_1()
                                            .child("Measure:"),
                                    )
                                    .children(
                                        [
                                            MeasureLevel::Nominal,
                                            MeasureLevel::Ordinal,
                                            MeasureLevel::Scale,
                                        ]
                                        .into_iter()
                                        .map(|lv| {
                                            let is_cur = self.var_measure == lv;
                                            Button::new(format!("epi-measure-{}", lv.as_str()))
                                                .compact()
                                                .map(|b| if is_cur { b.primary() } else { b.ghost() })
                                                .label(lv.as_str())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.var_measure = lv;
                                                    cx.notify();
                                                }))
                                        }),
                                    )
                                    .child(
                                        Button::new("epi-var-apply")
                                            .compact()
                                            .primary()
                                            .label("Apply")
                                            .tooltip("Save variable metadata to TableMeta & syntax log")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_variable_edit(cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(px(95.)).text_xs().text_color(muted).child("Label:"))
                            .child(div().flex_1().child(Input::new(&self.var_label_input).small())),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(95.))
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Missing codes:"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.var_missing_input).small()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(95.))
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Value labels:"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.var_values_input).small()),
                            ),
                    ),
            )
    }

    fn render_output_viewer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let selected_ix = self
            .selected_output
            .min(self.outputs.len().saturating_sub(1));
        let active_item = self.outputs.get(selected_ix);

        v_flex()
            .size_full()
            .min_h_0()
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("Output Viewer ({} items)", self.outputs.len())),
                    )
                    .child(
                        Button::new("epi-clear-outputs")
                            .compact()
                            .ghost()
                            .label("Clear")
                            .tooltip("Clear Output Viewer outline")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.outputs.clear();
                                this.selected_output = 0;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("epi-output-outline-split")
                        .child(
                            resizable_panel().size(px(185.)).child(
                                v_flex()
                                    .id("epi-outline-scroll")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .border_r_1()
                                    .border_color(border)
                                    .bg(cx.theme().secondary)
                                    .children(self.outputs.iter().enumerate().map(|(ix, item)| {
                                        let is_sel = ix == selected_ix;
                                        div()
                                            .id(format!("epi-outline-{ix}"))
                                            .cursor_pointer()
                                            .px_2()
                                            .py_1()
                                            .border_b_1()
                                            .border_color(border)
                                            .when(is_sel, |d| d.bg(cx.theme().accent))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_output = ix;
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(if item.error.is_some() {
                                                        cx.theme().danger
                                                    } else {
                                                        fg
                                                    })
                                                    .truncate()
                                                    .child(format!("{}. {}", item.id, item.title)),
                                            )
                                    })),
                            ),
                        )
                        .child(resizable_panel().child(match active_item {
                            Some(item) => self.render_output_detail(item, cx).into_any_element(),
                            None => div()
                                .p_4()
                                .text_xs()
                                .text_color(muted)
                                .child("Select an analysis from the Analyze bar above to add results to the Output Viewer.")
                                .into_any_element(),
                        })),
                ),
            )
    }

    fn render_output_detail(&self, item: &OutputItem, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let tab = self.output_tab;
        let bl_copy = item.biolang_code.clone();
        let r_copy = item.r_check_code.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .child(
                v_flex()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(border)
                    .child(div().text_sm().text_color(fg).child(item.title.clone()))
                    .child(div().text_xs().text_color(muted).child(item.subtitle.clone()))
                    .child(
                        h_flex()
                            .gap_1()
                            .pt_1()
                            .child(
                                Button::new("epi-out-tables")
                                    .compact()
                                    .map(|b| if tab == OutputTab::Tables { b.primary() } else { b.ghost() })
                                    .label("Pivot Tables")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.output_tab = OutputTab::Tables;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("epi-out-bl")
                                    .compact()
                                    .map(|b| if tab == OutputTab::BioLang { b.primary() } else { b.ghost() })
                                    .label("BioLang (.bl)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.output_tab = OutputTab::BioLang;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("epi-out-r")
                                    .compact()
                                    .map(|b| if tab == OutputTab::CheckInR { b.primary() } else { b.ghost() })
                                    .label("Check in R")
                                    .tooltip("Reproducible R script to independently verify these numbers")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.output_tab = OutputTab::CheckInR;
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1())
                            .when(tab == OutputTab::BioLang && !bl_copy.is_empty(), |bar| {
                                bar.child(
                                    Button::new("epi-copy-bl")
                                        .compact()
                                        .ghost()
                                        .label("Copy .bl")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                bl_copy.clone(),
                                            ));
                                            this.set_status("Copied BioLang syntax to clipboard", cx);
                                        })),
                                )
                            })
                            .when(tab == OutputTab::CheckInR && !r_copy.is_empty(), |bar| {
                                bar.child(
                                    Button::new("epi-copy-r")
                                        .compact()
                                        .ghost()
                                        .label("Copy R Script")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                r_copy.clone(),
                                            ));
                                            this.set_status(
                                                "Copied R cross-check script to clipboard",
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                v_flex()
                    .id("epi-detail-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_3()
                    .gap_3()
                    .when_some(item.error.clone(), |body, err| {
                        body.child(
                            div()
                                .p_2()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().danger)
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(err),
                        )
                    })
                    .when(tab == OutputTab::Tables, |body| {
                        body.children(item.tables.iter().map(|tbl| {
                            render_pivot_table(tbl, border, fg, muted, cx.theme().secondary)
                        }))
                        .when(!item.notes.is_empty(), |body| {
                            body.child(
                                v_flex()
                                    .gap_1()
                                    .p_2()
                                    .rounded_md()
                                    .bg(cx.theme().secondary)
                                    .children(item.notes.iter().map(|n| {
                                        div().text_xs().text_color(muted).child(format!("• {n}"))
                                    })),
                            )
                        })
                    })
                    .when(tab == OutputTab::BioLang, |body| {
                        body.child(
                            div()
                                .p_3()
                                .rounded_md()
                                .border_1()
                                .border_color(border)
                                .bg(cx.theme().secondary)
                                .font_family("Consolas")
                                .text_xs()
                                .text_color(fg)
                                .child(item.biolang_code.clone()),
                        )
                    })
                    .when(tab == OutputTab::CheckInR, |body| {
                        body.child(
                            div()
                                .p_3()
                                .rounded_md()
                                .border_1()
                                .border_color(border)
                                .bg(cx.theme().secondary)
                                .font_family("Consolas")
                                .text_xs()
                                .text_color(fg)
                                .child(item.r_check_code.clone()),
                        )
                    }),
            )
    }

    fn render_about_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::black().opacity(0.45))
            .child(
                v_flex()
                    .w(px(440.))
                    .p_4()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(div().text_base().child("BioLang Epi"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Version {} · MIT License · Powered by BioLang (lean stats/epi engine)",
                                env!("CARGO_PKG_VERSION")
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child("Native SPSS-style public health & epidemiology workbench: pure-Rust .sav/.dta import, variable dictionaries with declared missing codes, R-verified epidemiology tables, reproducible .bl script export, and Check in R."),
                    )
                    .child(
                        h_flex().pt_2().justify_end().child(
                            Button::new("epi-close-about")
                                .small()
                                .primary()
                                .label("Close")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_about = false;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
    }
}

impl Render for EpiApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &OpenDataset, window, cx| {
                this.open_dataset_dialog(window, cx)
            }))
            .on_action(cx.listener(|this, _: &LoadSampleCohort, window, cx| {
                this.load_sample(window, cx)
            }))
            .on_action(cx.listener(|this, _: &SaveScript, window, cx| {
                this.save_script_dialog(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ViewData, _, cx| {
                this.view_tab = ViewTab::Data;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ViewVariables, window, cx| {
                this.view_tab = ViewTab::Variables;
                this.sync_var_editor(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleLabels, _, cx| {
                this.dataset.show_value_labels = !this.dataset.show_value_labels;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AnalyzeTable1, _, cx| {
                this.select_analysis(AnalysisKind::Table1, cx)
            }))
            .on_action(cx.listener(|this, _: &AnalyzeDescriptives, _, cx| {
                this.select_analysis(AnalysisKind::Descriptives, cx)
            }))
            .on_action(cx.listener(|this, _: &AnalyzeTwoByTwo, _, cx| {
                this.select_analysis(AnalysisKind::TwoByTwo, cx)
            }))
            .on_action(cx.listener(|this, _: &AnalyzeMantelHaenszel, _, cx| {
                this.select_analysis(AnalysisKind::MantelHaenszel, cx)
            }))
            .on_action(cx.listener(|this, _: &AnalyzeDiagnostic, _, cx| {
                this.select_analysis(AnalysisKind::Diagnostic, cx)
            }))
            .on_action(cx.listener(|this, _: &AnalyzeSurveyMean, _, cx| {
                this.select_analysis(AnalysisKind::SurveyMean, cx)
            }))
            .on_action(cx.listener(|this, _: &ClearOutputs, _, cx| {
                this.outputs.clear();
                this.selected_output = 0;
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &ThemeLight, window, cx| {
                Theme::change(ThemeMode::Light, Some(window), cx);
            }))
            .on_action(cx.listener(|_, _: &ThemeDark, window, cx| {
                Theme::change(ThemeMode::Dark, Some(window), cx);
            }))
            .on_action(cx.listener(|_, _: &ThemeSystem, window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &ShowAbout, _, cx| {
                this.show_about = true;
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .child(self.render_toolbar(cx))
            .child(self.render_action_bar(cx))
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("epi-main-split")
                        .child(resizable_panel().child(self.render_left_pane(cx)))
                        .child(
                            resizable_panel()
                                .size(px(560.))
                                .child(self.render_output_viewer(cx)),
                        ),
                ),
            )
            .when_some(self.last_error.clone(), |root, err| {
                root.child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .border_t_1()
                        .border_color(cx.theme().danger)
                        .bg(cx.theme().secondary)
                        .child(div().flex_1().text_xs().text_color(cx.theme().danger).child(err))
                        .child(
                            Button::new("epi-dismiss-err")
                                .compact()
                                .ghost()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.last_error = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                h_flex()
                    .h(px(24.))
                    .px_3()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.status.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("BioLang Epi · SPSS/Stata-compatible"),
                    ),
            )
            .when(self.show_about, |root| root.child(self.render_about_modal(cx)))
    }
}

fn col_hdr(title: &str, width: f32, border: Hsla, color: Hsla) -> impl IntoElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(color)
        .border_r_1()
        .border_color(border)
        .child(title.to_string())
}

fn col_cell(text: String, width: f32, border: Hsla, color: Hsla) -> impl IntoElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .px_2()
        .py_1()
        .text_xs()
        .truncate()
        .border_r_1()
        .border_color(border)
        .text_color(color)
        .child(text)
}

fn render_pivot_table(
    tbl: &OutputTable,
    border: Hsla,
    fg: Hsla,
    muted: Hsla,
    header_bg: Hsla,
) -> impl IntoElement {
    v_flex()
        .gap_1()
        .child(div().text_xs().text_color(fg).child(tbl.title.clone()))
        .child(
            v_flex()
                .border_1()
                .border_color(border)
                .rounded_sm()
                .child(
                    h_flex()
                        .bg(header_bg)
                        .border_b_1()
                        .border_color(border)
                        .children(tbl.columns.iter().enumerate().map(|(ci, col)| {
                            let w = if ci == 0 { 190. } else { 112. };
                            col_hdr(col, w, border, muted)
                        })),
                )
                .children(tbl.rows.iter().map(|row| {
                    h_flex()
                        .border_b_1()
                        .border_color(border)
                        .children(row.iter().enumerate().map(|(ci, cell)| {
                            let w = if ci == 0 { 190. } else { 112. };
                            col_cell(cell.clone(), w, border, fg)
                        }))
                })),
        )
}

fn main() {
    let initial_file = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .map(|p| std::path::absolute(&p).unwrap_or(p));

    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        cx.bind_keys(keybindings());

        gpui_kit::component::GlobalState::global_mut(cx)
            .set_app_menus(menus().into_iter().map(|m| m.owned()).collect());
        cx.set_menus(menus());
        Theme::sync_system_appearance(None, cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1400.), px(880.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("BioLang Epi".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| EpiApp::new(initial_file, window, cx))
        })
        .expect("failed to open the BioLang Epi window");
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
    fn epi_keybindings_and_menus_build_cleanly() {
        assert!(!keybindings().is_empty());
        assert_eq!(menus().len(), 6);
    }
}
