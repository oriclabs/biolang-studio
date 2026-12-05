//! `biolang-view` — lightweight standalone GPUI viewer for bioinformatics and
//! tabular files (CSV, TSV, BED, GFF/GTF, VCF, FASTA, FASTQ, SAM, BAM, bigWig,
//! `.gz`/`.bgz`, and images), with paged loading, structured biologist filters,
//! and a live Column Statistics drawer.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use biolang_studio::session::group_thousands;
use biolang_studio::table::{Direction, TableView};
use biolang_studio::table_stats::{self, ColumnDetail, ColumnSummary};
use biolang_studio::{settings, viewer};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _, Theme};
use gpui_kit::{
    div, img, prelude::FluentBuilder as _, px, size, App, AppContext as _, Bounds, Context, Entity,
    FocusHandle, Image, ImageFormat, InteractiveElement as _, IntoElement, KeyBinding, ObjectFit,
    ParentElement as _, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowOptions,
};

gpui_kit::actions!(biolang_view, [OpenFile, CloseTab, Quit]);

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
        KeyBinding::new(primary!("o"), OpenFile, None),
        KeyBinding::new(primary!("w"), CloseTab, None),
        KeyBinding::new(primary!("q"), Quit, None),
    ]
}

fn main() {
    let targets: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .map(|path| std::path::absolute(&path).unwrap_or(path))
        .collect();

    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        cx.bind_keys(keybindings());
        match settings::load_theme() {
            Some(mode) => Theme::change(mode, None, cx),
            None => Theme::sync_system_appearance(None, cx),
        }

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(820.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("BioLang View".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| ViewerApp::new(targets, window, cx))
        })
        .expect("failed to open BioLang View window");
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

struct TabDoc {
    id: usize,
    path: PathBuf,
    kind: TabKind,
}

enum TabKind {
    Table {
        format: viewer::Format,
        view: Arc<TableView>,
        state: Entity<TableState<ViewGrid>>,
        filter: Entity<InputState>,
        offset: usize,
        truncated: bool,
        _changes: Subscription,
    },
    Image(Arc<Image>),
}

struct ViewerApp {
    focus: FocusHandle,
    tabs: Vec<TabDoc>,
    active: usize,
    next_id: usize,
    status: SharedString,
}

impl ViewerApp {
    fn new(targets: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self {
            focus: cx.focus_handle(),
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            status: "Open a bio or tabular file (Ctrl+O) or pass paths on the command line.".into(),
        };
        for path in targets {
            if path.is_file() {
                app.open_path(&path, window, cx);
            }
        }
        app.focus.focus(window, cx);
        app
    }

    fn build_table_state(
        view: Arc<TableView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TableState<ViewGrid>>, Entity<InputState>, Subscription) {
        let grid = ViewGrid::new(view);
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
        (state, filter, changes)
    }

    fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.path == path) {
            self.active = index;
            cx.notify();
            return;
        }
        let name = file_name(path);

        if let Some(image_fmt) = image_format(path) {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let id = self.next_id;
                    self.next_id += 1;
                    self.tabs.push(TabDoc {
                        id,
                        path: path.to_path_buf(),
                        kind: TabKind::Image(Arc::new(Image::from_bytes(image_fmt, bytes))),
                    });
                    self.active = self.tabs.len() - 1;
                    self.status = format!("Viewing {name}").into();
                }
                Err(error) => self.status = format!("Cannot open {name}: {error}").into(),
            }
            cx.notify();
            return;
        }

        let Some(format) = viewer::Format::of(path) else {
            self.status = format!("Unsupported file format: {name}").into();
            cx.notify();
            return;
        };

        match viewer::load(path, format) {
            Ok(loaded) => {
                let view = Arc::new(loaded.view);
                let (state, filter, changes) = Self::build_table_state(view.clone(), window, cx);
                let id = self.next_id;
                self.next_id += 1;
                self.tabs.push(TabDoc {
                    id,
                    path: path.to_path_buf(),
                    kind: TabKind::Table {
                        format,
                        view,
                        state,
                        filter,
                        offset: loaded.offset,
                        truncated: loaded.truncated,
                        _changes: changes,
                    },
                });
                self.active = self.tabs.len() - 1;
                self.status = format!("Viewing {name}").into();
            }
            Err(error) => self.status = format!("{name}: {error}").into(),
        }
        cx.notify();
    }

    fn load_page(
        &mut self,
        id: usize,
        new_offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let (path, format, keep_stats) = match &self.tabs[index].kind {
            TabKind::Table { format, state, .. } => (
                self.tabs[index].path.clone(),
                *format,
                state.read(cx).delegate().show_stats,
            ),
            TabKind::Image(_) => return,
        };
        let name = file_name(&path);
        match viewer::load_page(&path, format, new_offset, viewer::MAX_ROWS) {
            Ok(loaded) => {
                let view = Arc::new(loaded.view);
                let (state, filter, changes) = Self::build_table_state(view.clone(), window, cx);
                if keep_stats {
                    state.update(cx, |s, _| s.delegate_mut().toggle_stats());
                }
                self.tabs[index].kind = TabKind::Table {
                    format,
                    view,
                    state,
                    filter,
                    offset: loaded.offset,
                    truncated: loaded.truncated,
                    _changes: changes,
                };
                self.status = format!("Viewing {name}").into();
            }
            Err(error) => self.status = format!("{name}: {error}").into(),
        }
        cx.notify();
    }

    fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open bioinformatics or tabular file".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    for path in paths {
                        this.open_path(&path, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn close_tab(&mut self, _: &CloseTab, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.get(self.active).map(|tab| tab.id) {
            self.remove_tab(id, cx);
        }
    }

    fn remove_tab(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        cx.notify();
    }

    fn render_stats_drawer(
        &self,
        scope_id: usize,
        stats: &[ColumnSummary],
        filter_input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let warning = theme.warning;
        let primary = theme.primary;
        let border = theme.border;
        let hover_bg = theme.list_hover;
        let mono = theme.mono_font_family.clone();

        v_flex()
            .size_full()
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(muted)
                    .border_b_1()
                    .border_color(border)
                    .child(format!("Column Stats ({} cols)", stats.len())),
            )
            .child(
                div()
                    .id(("view-stats-list", scope_id))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_xs()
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

                        let detail = match &col.detail {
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
                                        .child(format!("min {}", table_stats::format_stat(num.min)))
                                        .child(format!("med {}", table_stats::format_stat(num.median)))
                                        .child(format!("max {}", table_stats::format_stat(num.max))),
                                )
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .font_family(mono.clone())
                                        .text_color(muted)
                                        .child(format!(
                                            "μ {} ± {}",
                                            table_stats::format_stat(num.mean),
                                            table_stats::format_stat(num.sd)
                                        ))
                                        .child(format!(
                                            "IQR {}–{}",
                                            table_stats::format_stat(num.q25),
                                            table_stats::format_stat(num.q75)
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
                                            .id(("view-cat", scope_id * 10_000 + col_ix * 16 + cat_ix))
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
                                    .child(div().text_color(missing_color).child(missing_text)),
                            )
                            .child(detail)
                    })),
            )
    }
}

impl Render for ViewerApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let tab_els: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let id = tab.id;
                let is_active = index == self.active;
                h_flex()
                    .id(("vtab", id))
                    .h_full()
                    .flex_none()
                    .pl_3()
                    .pr_1()
                    .gap_1()
                    .items_center()
                    .text_sm()
                    .border_r_1()
                    .border_color(border)
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().background))
                    .when(!is_active, |el| el.text_color(muted))
                    .child(file_name(&tab.path))
                    .child(
                        div()
                            .id(("vclose", id))
                            .px_1p5()
                            .rounded_sm()
                            .text_color(muted)
                            .hover(|close| close.bg(cx.theme().list_hover))
                            .child("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.remove_tab(id, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active = index;
                        cx.notify();
                    }))
            })
            .collect();

        let body = match self.tabs.get(self.active) {
            None => div()
                .size_full()
                .p_6()
                .text_sm()
                .text_color(muted)
                .child("Open any CSV, TSV, BED, GFF/GTF, VCF, FASTA, FASTQ, SAM, BAM, bigWig, .gz/.bgz, or image file.")
                .into_any_element(),
            Some(tab) => match &tab.kind {
                TabKind::Image(image) => div()
                    .size_full()
                    .p(px(16.))
                    .bg(gpui_kit::white())
                    .child(
                        div().size_full().relative().overflow_hidden().child(
                            img(image.clone())
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                    )
                    .into_any_element(),
                TabKind::Table {
                    format,
                    view,
                    state,
                    filter,
                    offset,
                    truncated,
                    ..
                } => {
                    let id = tab.id;
                    let offset = *offset;
                    let truncated = *truncated;
                    let (shown, show_stats, stats) = {
                        let grid = state.read(cx).delegate();
                        (grid.shown(), grid.show_stats, grid.stats.clone())
                    };
                    let state_for_stats = state.clone();
                    let filter_for_stats = filter.clone();
                    let paged = offset > 0 || truncated;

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
                                        .text_xs()
                                        .text_color(muted)
                                        .child(page_caption(*format, view, offset, shown, truncated)),
                                )
                                .when(paged, |bar| {
                                    bar.when(offset > 0, |bar| {
                                        let prev = offset.saturating_sub(viewer::MAX_ROWS);
                                        bar.child(
                                            Button::new(("vprev", id))
                                                .small()
                                                .ghost()
                                                .label("◀ Prev")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.load_page(id, prev, window, cx)
                                                })),
                                        )
                                    })
                                    .when(truncated, |bar| {
                                        let next = offset + viewer::MAX_ROWS;
                                        bar.child(
                                            Button::new(("vnext", id))
                                                .small()
                                                .ghost()
                                                .label("Next ▶")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.load_page(id, next, window, cx)
                                                })),
                                        )
                                    })
                                })
                                .child(div().w(px(260.)).child(Input::new(filter).small()))
                                .child(
                                    Button::new(("vstats", id))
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
                                ),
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
                                        .child(DataTable::new(state).stripe(true)),
                                )
                                .when(show_stats, |row| {
                                    row.child(
                                        div()
                                            .w(px(280.))
                                            .flex_none()
                                            .h_full()
                                            .border_l_1()
                                            .border_color(border)
                                            .child(self.render_stats_drawer(
                                                id,
                                                &stats,
                                                filter_for_stats.clone(),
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
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::close_tab))
            .on_action(|_: &Quit, window, _| window.remove_window())
            .child(
                h_flex()
                    .h(px(36.))
                    .flex_none()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(cx.theme().title_bar)
                    .child(
                        div()
                            .px_2()
                            .child(
                                Button::new("open-btn")
                                    .small()
                                    .ghost()
                                    .label("Open…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_file(&OpenFile, window, cx)
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .id("view-tabs")
                            .flex_1()
                            .h_full()
                            .overflow_x_scroll()
                            .children(tab_els),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(
                h_flex()
                    .h(px(24.))
                    .px_3()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .border_t_1()
                    .border_color(border)
                    .bg(cx.theme().title_bar)
                    .child(self.status.clone()),
            )
    }
}

struct ViewGrid {
    view: Arc<TableView>,
    columns: Vec<Column>,
    filter: String,
    sort: Option<(usize, Direction)>,
    order: Vec<usize>,
    show_stats: bool,
    stats: Vec<ColumnSummary>,
}

impl ViewGrid {
    fn new(view: Arc<TableView>) -> Self {
        let columns = view
            .columns
            .iter()
            .zip(&view.types)
            .enumerate()
            .map(|(index, (name, kind))| {
                let widest = view
                    .rows
                    .iter()
                    .take(200)
                    .filter_map(|row| row.get(index))
                    .map(|cell| cell.chars().count())
                    .max()
                    .unwrap_or(0)
                    .max(name.chars().count() + kind.len() + 2);
                let width = (widest as f32 * 8. + 28.).clamp(70., 560.);
                let col = Column::new(format!("vc{index}"), format!("{name}  {kind}"))
                    .width(px(width))
                    .sortable();
                if matches!(*kind, "int" | "dbl") {
                    col.text_right()
                } else {
                    col
                }
            })
            .collect();
        let order = (0..view.rows.len()).collect();
        Self {
            view,
            columns,
            filter: String::new(),
            sort: None,
            order,
            show_stats: false,
            stats: Vec::new(),
        }
    }

    fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        self.order = biolang_studio::table::arrange(&self.view, &self.filter, self.sort);
        if self.show_stats {
            self.stats = table_stats::summarize(&self.view, &self.order);
        }
    }

    fn toggle_stats(&mut self) {
        self.show_stats = !self.show_stats;
        if self.show_stats {
            self.stats = table_stats::summarize(&self.view, &self.order);
        }
    }

    fn shown(&self) -> usize {
        self.order.len()
    }
}

impl TableDelegate for ViewGrid {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.order.len()
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort = match sort {
            ColumnSort::Ascending => Some((col_ix, Direction::Ascending)),
            ColumnSort::Descending => Some((col_ix, Direction::Descending)),
            ColumnSort::Default => None,
        };
        self.order = biolang_studio::table::arrange(&self.view, &self.filter, self.sort);
        cx.notify();
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        self.order
            .get(row_ix)
            .and_then(|&row| self.view.rows.get(row))
            .and_then(|row| row.get(col_ix))
            .cloned()
            .unwrap_or_default()
    }
}

fn page_caption(
    format: viewer::Format,
    view: &TableView,
    offset: usize,
    shown: usize,
    truncated: bool,
) -> String {
    let columns = view.columns.len();
    let label = format.label();
    let mut caption = if offset > 0 || truncated {
        let start = offset + usize::from(!view.rows.is_empty());
        let end = offset + view.rows.len();
        let more = if truncated { " (more)" } else { "" };
        format!(
            "{label} · rows {}–{} × {columns} cols{more}",
            group_thousands(start),
            group_thousands(end)
        )
    } else {
        format!("{label} · {} rows × {columns} cols", group_thousands(view.rows.len()))
    };
    if shown < view.rows.len() {
        caption.push_str(&format!(" · {} match", group_thousands(shown)));
    }
    caption
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn image_format(path: &Path) -> Option<ImageFormat> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "svg" => ImageFormat::Svg,
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        _ => return None,
    })
}

fn format_filter_clause(column: &str, value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        let escaped = value.replace('"', "");
        format!("{column}=\"{escaped}\"")
    } else {
        format!("{column}={value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_keybindings_parse_cleanly() {
        assert!(!keybindings().is_empty());
        let _ = KeyBinding::new("cmd-o", OpenFile, None);
    }
}
