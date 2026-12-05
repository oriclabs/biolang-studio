// Release builds open cleanly as a GUI application without a console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod pzfx;

use std::path::PathBuf;
use std::sync::Arc;

use engine::{AnalysisResult, ExperimentSheet, ResultTable, StudyDesign};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::{
    h_flex, h_resizable, resizable_panel, v_flex, v_resizable, ActiveTheme as _, Disableable as _,
    Sizable as _, Theme, ThemeMode,
};
use gpui_kit::{
    div, img, prelude::FluentBuilder as _, px, size, App, AppContext as _, Bounds, ClipboardItem,
    Context, Entity, FocusHandle, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement,
    KeyBinding, Menu, MenuItem, ObjectFit, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, TitlebarOptions,
    Window, WindowBounds, WindowOptions,
};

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
    lab,
    [
        ImportPzfx,
        ImportCsv,
        ExportScript,
        SaveSvg,
        NewColumnTable,
        NewDoseResponseTable,
        NewSurvivalTable,
        NewContingencyTable,
        ThemeLight,
        ThemeDark,
        ThemeSystem,
        ShowAbout,
        Quit
    ]
);

fn keybindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(primary!("o"), ImportPzfx, None),
        KeyBinding::new(primary!("s"), ExportScript, None),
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
                MenuItem::action("Import Prism (.pzfx)…", ImportPzfx),
                MenuItem::action("Import CSV / TSV into Active Design…", ImportCsv),
                MenuItem::separator(),
                MenuItem::action("Save Graph as SVG…", SaveSvg),
                MenuItem::action("Export Reproducible Script (.bl)…", ExportScript),
                MenuItem::separator(),
                MenuItem::action("Exit", Quit),
            ],
        ),
        menu(
            "New Table",
            vec![
                MenuItem::action("Column (t-test / ANOVA)", NewColumnTable),
                MenuItem::action("XY Dose–Response (4PL / IC50)", NewDoseResponseTable),
                MenuItem::action("Survival (Kaplan–Meier / Log-Rank)", NewSurvivalTable),
                MenuItem::action("Contingency (2×2 / Fisher's Exact)", NewContingencyTable),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Light Theme", ThemeLight),
                MenuItem::action("Dark Theme", ThemeDark),
                MenuItem::action("Match System Theme", ThemeSystem),
            ],
        ),
        menu("Help", vec![MenuItem::action("About BioLang Lab", ShowAbout)]),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ResultTab {
    #[default]
    Tables,
    BioLang,
    CheckInR,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DataMode {
    #[default]
    Grid,
    EditTsv,
}

struct LabApp {
    focus: FocusHandle,
    menu_bar: Entity<AppMenuBar>,
    sheets: Vec<ExperimentSheet>,
    selected: usize,
    next_id: usize,
    analysis: AnalysisResult,
    graph_image: Option<Arc<Image>>,
    data_mode: DataMode,
    tsv_editor: Entity<EditorState>,
    result_tab: ResultTab,
    loading: bool,
    load_gen: u64,
    show_about: bool,
    last_error: Option<SharedString>,
    status: SharedString,
}

impl LabApp {
    fn new(initial_file: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sheets = ExperimentSheet::starter_project();
        let analysis = engine::analyze_sheet(&sheets[0]);
        let graph_image = svg_to_image(&analysis.svg);
        let tsv_editor = cx.new(|cx| EditorState::new(window, cx));
        let initial_tsv = sheets[0].to_tsv();
        tsv_editor.update(cx, |s, cx| s.set_value(initial_tsv, window, cx));

        let mut app = Self {
            focus: cx.focus_handle(),
            menu_bar: AppMenuBar::new(cx),
            sheets,
            selected: 0,
            next_id: 5,
            analysis,
            graph_image,
            data_mode: DataMode::Grid,
            tsv_editor,
            result_tab: ResultTab::Tables,
            loading: false,
            load_gen: 0,
            show_about: false,
            last_error: None,
            status: "Ready — 4 Prism-style starter experiments loaded".into(),
        };
        if let Some(path) = initial_file {
            app.import_path(path, window, cx);
        }
        app
    }

    fn active_sheet(&self) -> Option<&ExperimentSheet> {
        self.sheets.get(self.selected)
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

    fn recompute_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheets.get(self.selected) else {
            return;
        };
        let tsv = sheet.to_tsv();
        let res = engine::analyze_sheet(sheet);
        self.graph_image = svg_to_image(&res.svg);
        if let Some(err) = &res.error {
            self.last_error = Some(err.clone().into());
        } else {
            self.last_error = None;
        }
        self.analysis = res;
        self.tsv_editor
            .update(cx, |s, cx| s.set_value(tsv, window, cx));
        cx.notify();
    }

    fn select_sheet(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.sheets.len() {
            self.selected = ix;
            self.data_mode = DataMode::Grid;
            self.recompute_active(window, cx);
            if let Some(s) = self.active_sheet() {
                self.status = format!("{} ({})", s.title, s.design.label()).into();
            }
            cx.notify();
        }
    }

    fn add_new_table(&mut self, design: StudyDesign, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let sheet = match design {
            StudyDesign::Column => ExperimentSheet::sample_column(id),
            StudyDesign::DoseResponseXY => ExperimentSheet::sample_dose_response(id),
            StudyDesign::Survival => ExperimentSheet::sample_survival(id),
            StudyDesign::Contingency => ExperimentSheet::sample_contingency(id),
        };
        let title = sheet.title.clone();
        self.sheets.push(sheet);
        self.selected = self.sheets.len() - 1;
        self.recompute_active(window, cx);
        self.set_status(format!("Created {} table: {title}", design.label()), cx);
    }

    fn apply_tsv_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.tsv_editor.read(cx).value().to_string();
        let Some(sheet) = self.sheets.get_mut(self.selected) else {
            return;
        };
        match sheet.apply_delimited(&text) {
            Ok(()) => {
                self.data_mode = DataMode::Grid;
                self.recompute_active(window, cx);
                self.set_status("Updated data & recalculated linked analysis + graph", cx);
            }
            Err(err) => self.report_error(err, cx),
        }
    }

    fn import_dialog(&mut self, pzfx_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = if pzfx_only {
            "Import GraphPad Prism (.pzfx) file"
        } else {
            "Import CSV / TSV file into active study design"
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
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
                        this.update(cx, |this, cx| this.import_path(path, window, cx));
                    }
                });
            })
            .detach();
    }

    fn import_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.load_gen = self.load_gen.wrapping_add(1);
        let gen = self.load_gen;
        let design = self
            .active_sheet()
            .map(|s| s.design)
            .unwrap_or(StudyDesign::Column);
        let start_id = self.next_id;
        let display = path.display().to_string();
        self.status = format!("Importing {display}…").into();
        cx.notify();

        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let is_pzfx = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("pzfx"));
                        if is_pzfx {
                            let xml = std::fs::read_to_string(&path)
                                .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
                            pzfx::parse_pzfx(&xml, start_id)
                        } else {
                            ExperimentSheet::load_delimited_file(&path, design, start_id)
                                .map(|s| vec![s])
                        }
                    })
                    .await;
                let _ = cx.update(|window, cx| {
                    let Some(this) = weak.upgrade() else { return };
                    this.update(cx, |this, cx| {
                        if this.load_gen != gen {
                            return;
                        }
                        this.loading = false;
                        match res {
                            Ok(imported) => {
                                let count = imported.len();
                                let first_new = this.sheets.len();
                                this.next_id += count;
                                this.sheets.extend(imported);
                                this.selected = first_new;
                                this.data_mode = DataMode::Grid;
                                this.recompute_active(window, cx);
                                this.set_status(
                                    format!("Imported {count} table(s) from {display}"),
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

    fn save_file_dialog(
        &mut self,
        default_name: &'static str,
        content: String,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some(default_name));
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(dest))) = receiver.await else {
                    return;
                };
                let write_res = std::fs::write(&dest, content);
                let _ = cx.update(|_, cx| {
                    if let Some(this) = weak.upgrade() {
                        this.update(cx, |this, cx| match write_res {
                            Ok(()) => {
                                this.set_status(format!("Saved {label} to {}", dest.display()), cx)
                            }
                            Err(e) => this.report_error(format!("Cannot save {label}: {e}"), cx),
                        });
                    }
                });
            })
            .detach();
    }

    // ---- Rendering -------------------------------------------------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self
            .active_sheet()
            .map(|s| format!("BioLang Lab — {} ({})", s.title, s.design.label()))
            .unwrap_or_else(|| "BioLang Lab".into());
        let svg_content = self.analysis.svg.clone();
        let bl_content = self.analysis.biolang_code.clone();

        h_flex()
            .h(px(36.))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar)
            .child(self.menu_bar.clone())
            .child(div().flex_1().text_center().text_sm().truncate().child(title))
            .child(
                Button::new("lab-import-pzfx")
                    .compact()
                    .ghost()
                    .label(if self.loading { "Importing…" } else { "Import .pzfx…" })
                    .disabled(self.loading)
                    .tooltip("Import tables directly from a GraphPad Prism (.pzfx) file")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.import_dialog(true, window, cx)
                    })),
            )
            .child(
                Button::new("lab-save-svg")
                    .compact()
                    .ghost()
                    .label("Save SVG…")
                    .tooltip("Save linked publication graph as vector SVG")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_file_dialog(
                            "figure.svg",
                            svg_content.clone(),
                            "SVG figure",
                            window,
                            cx,
                        )
                    })),
            )
            .child(
                Button::new("lab-export-bl")
                    .compact()
                    .primary()
                    .label("Export .bl…")
                    .tooltip("Save reproducible BioLang script for this experiment")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_file_dialog(
                            "experiment.bl",
                            bl_content.clone(),
                            "BioLang script",
                            window,
                            cx,
                        )
                    })),
            )
    }

    fn render_navigator(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let active_bg = cx.theme().accent;

        v_flex()
            .size_full()
            .min_h_0()
            .border_r_1()
            .border_color(border)
            .bg(cx.theme().secondary)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(muted)
                    .border_b_1()
                    .border_color(border)
                    .child("Experiment Tables (Linked)"),
            )
            .child(
                v_flex()
                    .id("lab-nav-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.sheets.iter().enumerate().map(|(ix, sheet)| {
                        let is_sel = ix == self.selected;
                        h_flex()
                            .id(format!("lab-sheet-{}", sheet.id))
                            .cursor_pointer()
                            .px_2()
                            .py_2()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .when(is_sel, |row| row.bg(active_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_sheet(ix, window, cx)
                            }))
                            .child(
                                div()
                                    .px_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(sheet.design.badge()),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(fg)
                                            .truncate()
                                            .child(sheet.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .truncate()
                                            .child(sheet.design.label()),
                                    ),
                            )
                    })),
            )
            .child(
                v_flex()
                    .p_2()
                    .gap_1()
                    .border_t_1()
                    .border_color(border)
                    .child(div().text_xs().text_color(muted).child("New Study Design:"))
                    .children(
                        [
                            StudyDesign::Column,
                            StudyDesign::DoseResponseXY,
                            StudyDesign::Survival,
                            StudyDesign::Contingency,
                        ]
                        .into_iter()
                        .map(|design| {
                            Button::new(format!("lab-new-{}", design.badge()))
                                .compact()
                                .ghost()
                                .label(format!("+ {}", design.label()))
                                .tooltip(design.description())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_new_table(design, window, cx)
                                }))
                        }),
                    )
                    .child(
                        Button::new("lab-nav-csv")
                            .compact()
                            .ghost()
                            .label("Import CSV / TSV…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import_dialog(false, window, cx)
                            })),
                    ),
            )
    }

    fn render_data_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let header_bg = cx.theme().secondary;
        let mode = self.data_mode;
        let tsv_copy = self
            .active_sheet()
            .map(ExperimentSheet::to_tsv)
            .unwrap_or_default();

        v_flex()
            .size_full()
            .min_h_0()
            .border_r_1()
            .border_color(border)
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(header_bg)
                    .child(
                        div()
                            .text_xs()
                            .text_color(fg)
                            .child(
                                self.active_sheet()
                                    .map(|s| format!("Data Table · {}", s.design.label()))
                                    .unwrap_or_else(|| "Data Table".into()),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("lab-mode-grid")
                            .compact()
                            .map(|b| if mode == DataMode::Grid { b.primary() } else { b.ghost() })
                            .label("Table")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.data_mode = DataMode::Grid;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("lab-mode-edit")
                            .compact()
                            .map(|b| if mode == DataMode::EditTsv { b.primary() } else { b.ghost() })
                            .label("Edit / Paste TSV")
                            .tooltip("Edit cells or paste tab/comma-separated data from Excel or Prism")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.data_mode = DataMode::EditTsv;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("lab-copy-tsv")
                            .compact()
                            .ghost()
                            .label("Copy TSV")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(tsv_copy.clone()));
                                this.set_status("Copied table as TSV to clipboard", cx);
                            })),
                    ),
            )
            .when_some(
                self.active_sheet().and_then(|s| s.source_note.clone()),
                |pane, note| {
                    pane.child(
                        div()
                            .px_3()
                            .py_1()
                            .text_xs()
                            .text_color(muted)
                            .border_b_1()
                            .border_color(border)
                            .child(note),
                    )
                },
            )
            .child(div().flex_1().min_h_0().child(match mode {
                DataMode::Grid => self.render_data_grid(cx).into_any_element(),
                DataMode::EditTsv => v_flex()
                    .size_full()
                    .p_3()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Paste tab- or comma-separated values below, then apply to update the linked graph & statistics."),
                            )
                            .child(
                                Button::new("lab-apply-tsv")
                                    .small()
                                    .primary()
                                    .label("Apply & Recalculate")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_tsv_edit(window, cx)
                                    })),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(Editor::new(&self.tsv_editor)))
                    .into_any_element(),
            }))
    }

    fn render_data_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(sheet) = self.active_sheet() else {
            return v_flex().id("lab-grid-empty").into_any_element();
        };
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let header_bg = cx.theme().secondary;
        let show_row_lbl = sheet.design == StudyDesign::Contingency;

        v_flex()
            .id("lab-grid-scroll")
            .size_full()
            .overflow_scroll()
            .child(
                h_flex()
                    .bg(header_bg)
                    .border_b_1()
                    .border_color(border)
                    .child(col_hdr(if show_row_lbl { "Group" } else { "#" }, if show_row_lbl { 110. } else { 42. }, border, muted))
                    .children(sheet.columns.iter().map(|c| col_hdr(c, 114., border, fg))),
            )
            .children(sheet.rows.iter().enumerate().map(|(ri, row)| {
                let first = if show_row_lbl {
                    sheet
                        .row_labels
                        .get(ri)
                        .cloned()
                        .unwrap_or_else(|| format!("Row {}", ri + 1))
                } else {
                    (ri + 1).to_string()
                };
                h_flex()
                    .border_b_1()
                    .border_color(border)
                    .child(col_cell(first, if show_row_lbl { 110. } else { 42. }, border, if show_row_lbl { fg } else { muted }))
                    .children(row.iter().map(|cell| {
                        let txt = cell.map(|v| format!("{v}")).unwrap_or_default();
                        col_cell(txt, 114., border, fg)
                    }))
            }))
            .into_any_element()
    }

    fn render_graph_and_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_resizable("lab-right-split")
            .child(
                resizable_panel()
                    .size(px(360.))
                    .child(self.render_graph_pane(cx)),
            )
            .child(resizable_panel().child(self.render_results_pane(cx)))
    }

    fn render_graph_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let svg_copy = self.analysis.svg.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(border)
                    .bg(cx.theme().secondary)
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Linked Publication Graph (SVG)"),
                    )
                    .child(
                        Button::new("lab-copy-svg")
                            .compact()
                            .ghost()
                            .label("Copy SVG")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(svg_copy.clone()));
                                this.set_status("Copied SVG markup to clipboard", cx);
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().bg(gpui_kit::white()).p_2().child(
                match &self.graph_image {
                    Some(image) => div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .child(
                            img(image.clone())
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element(),
                    None => div()
                        .p_4()
                        .text_xs()
                        .text_color(muted)
                        .child("No graph generated for current data.")
                        .into_any_element(),
                },
            ))
    }

    fn render_results_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let tab = self.result_tab;
        let bl_copy = self.analysis.biolang_code.clone();
        let r_copy = self.analysis.r_check_code.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(cx.theme().secondary)
                    .child(
                        Button::new("lab-res-tables")
                            .compact()
                            .map(|b| if tab == ResultTab::Tables { b.primary() } else { b.ghost() })
                            .label("Analysis Results")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.result_tab = ResultTab::Tables;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("lab-res-bl")
                            .compact()
                            .map(|b| if tab == ResultTab::BioLang { b.primary() } else { b.ghost() })
                            .label("BioLang (.bl)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.result_tab = ResultTab::BioLang;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("lab-res-r")
                            .compact()
                            .map(|b| if tab == ResultTab::CheckInR { b.primary() } else { b.ghost() })
                            .label("Check in R")
                            .tooltip("Exact R script to independently verify every statistic")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.result_tab = ResultTab::CheckInR;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .when(tab == ResultTab::BioLang && !bl_copy.is_empty(), |bar| {
                        bar.child(
                            Button::new("lab-copy-bl")
                                .compact()
                                .ghost()
                                .label("Copy .bl")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(bl_copy.clone()));
                                    this.set_status("Copied BioLang script to clipboard", cx);
                                })),
                        )
                    })
                    .when(tab == ResultTab::CheckInR && !r_copy.is_empty(), |bar| {
                        bar.child(
                            Button::new("lab-copy-r")
                                .compact()
                                .ghost()
                                .label("Copy R Script")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(r_copy.clone()));
                                    this.set_status("Copied R cross-check script to clipboard", cx);
                                })),
                        )
                    }),
            )
            .child(
                v_flex()
                    .id("lab-res-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_3()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().text_color(fg).child(self.analysis.title.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(self.analysis.subtitle.clone()),
                            ),
                    )
                    .when(tab == ResultTab::Tables, |body| {
                        body.children(self.analysis.tables.iter().map(|tbl| {
                            render_result_table(tbl, border, fg, muted, cx.theme().secondary)
                        }))
                        .when(!self.analysis.notes.is_empty(), |body| {
                            body.child(
                                v_flex()
                                    .gap_1()
                                    .p_2()
                                    .rounded_md()
                                    .bg(cx.theme().secondary)
                                    .children(self.analysis.notes.iter().map(|n| {
                                        div().text_xs().text_color(muted).child(format!("• {n}"))
                                    })),
                            )
                        })
                    })
                    .when(tab == ResultTab::BioLang, |body| {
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
                                .child(self.analysis.biolang_code.clone()),
                        )
                    })
                    .when(tab == ResultTab::CheckInR, |body| {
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
                                .child(self.analysis.r_check_code.clone()),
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
                    .child(div().text_base().child("BioLang Lab"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Version {} · MIT License · Powered by BioLang (lean stats engine)",
                                env!("CARGO_PKG_VERSION")
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child("Native Prism-style wet-lab & pharmacology workbench: experiment-shaped tables (Column, XY 4PL Dose–Response, Survival KM, Contingency 2×2), GraphPad Prism .pzfx import, linked SVG figures, reproducible .bl scripts, and Check in R."),
                    )
                    .child(
                        h_flex().pt_2().justify_end().child(
                            Button::new("lab-close-about")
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

impl Render for LabApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &ImportPzfx, window, cx| {
                this.import_dialog(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ImportCsv, window, cx| {
                this.import_dialog(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ExportScript, window, cx| {
                let code = this.analysis.biolang_code.clone();
                this.save_file_dialog("experiment.bl", code, "BioLang script", window, cx)
            }))
            .on_action(cx.listener(|this, _: &SaveSvg, window, cx| {
                let svg = this.analysis.svg.clone();
                this.save_file_dialog("figure.svg", svg, "SVG figure", window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewColumnTable, window, cx| {
                this.add_new_table(StudyDesign::Column, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewDoseResponseTable, window, cx| {
                this.add_new_table(StudyDesign::DoseResponseXY, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewSurvivalTable, window, cx| {
                this.add_new_table(StudyDesign::Survival, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewContingencyTable, window, cx| {
                this.add_new_table(StudyDesign::Contingency, window, cx)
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
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("lab-main-split")
                        .child(
                            resizable_panel()
                                .size(px(225.))
                                .child(self.render_navigator(cx)),
                        )
                        .child(
                            resizable_panel()
                                .size(px(450.))
                                .child(self.render_data_pane(cx)),
                        )
                        .child(resizable_panel().child(self.render_graph_and_results(cx))),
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
                            Button::new("lab-dismiss-err")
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
                            .child("BioLang Lab · Prism .pzfx compatible"),
                    ),
            )
            .when(self.show_about, |root| root.child(self.render_about_modal(cx)))
    }
}

fn svg_to_image(svg: &str) -> Option<Arc<Image>> {
    if svg.trim().is_empty() {
        None
    } else {
        Some(Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            svg.as_bytes().to_vec(),
        )))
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
        .truncate()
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

fn render_result_table(
    tbl: &ResultTable,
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
                size(px(1440.), px(900.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("BioLang Lab".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| LabApp::new(initial_file, window, cx))
        })
        .expect("failed to open the BioLang Lab window");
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
    fn lab_keybindings_and_menus_build_cleanly() {
        assert!(!keybindings().is_empty());
        assert_eq!(menus().len(), 4);
    }
}
