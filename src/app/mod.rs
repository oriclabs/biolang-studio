//! The studio window: sidebar, document tabs, console and REPL, inspector,
//! results.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    CompletionProvider, Copy, Cut, DefinitionProvider, Editor, EditorState, HoverProvider, Input,
    InputEvent, InputState, Paste, Position, Redo, Rope, Search, SelectAll, Undo,
};
use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use gpui_kit::component::{
    h_flex, h_resizable, resizable_panel, v_flex, v_resizable, ActiveTheme as _, Disableable as _,
    Sizable as _, Theme, ThemeMode,
};
use gpui_kit::{
    div, img, prelude::FluentBuilder as _, px, App, AppContext as _, Context, Entity, FocusHandle,
    Image, ImageFormat, InteractiveElement as _, IntoElement, Menu, MenuItem, ObjectFit,
    ParentElement as _,
    PathPromptOptions, PromptLevel, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, Task, Window,
};

use crate::files::{self, Entry};
use crate::session::{group_thousands, Command, Event, ResultView, Session, Variable};
use crate::table::{Direction, TableView};
use crate::viewer;

gpui_kit::actions!(
    studio,
    [
        RunScript,
        RunSelection,
        StopRun,
        RestartSession,
        CopyConsole,
        SaveFile,
        OpenFile,
        OpenFolder,
        NewFile,
        NewNotebook,
        NewBioProject,
        CloseTab,
        FormatDocument,
        FindInFiles,
        OpenPalette,
        GoToSymbol,
        ClosePalette,
        PalettePrev,
        PaletteNext,
        ClearConsole,
        ClearResults,
        TogglePipeTrace,
        OpenGenomeBrowser,
        OpenApiClient,
        ShowShortcuts,
        ShowAbout,
        ModeSimple,
        ModeWorkbench,
        ModeAnalysis,
        ModeFocus,
        HistoryPrevious,
        HistoryNext,
        TermHistoryPrevious,
        TermHistoryNext,
        ThemeLight,
        ThemeDark,
        ThemeSystem,
        Quit
    ]
);

/// The application menus. On Windows and Linux they are drawn by the window's
/// own menu bar; macOS puts the same list in the system menu bar.
pub fn menus() -> Vec<Menu> {
    let menu = |name: &'static str, items: Vec<MenuItem>| Menu {
        name: name.into(),
        items,
        disabled: false,
    };
    vec![
        menu(
            "File",
            vec![
                MenuItem::action("New File", NewFile),
                MenuItem::action("New Notebook", NewNotebook),
                MenuItem::action("New Bio Project…", NewBioProject),
                MenuItem::action("Open File…", OpenFile),
                MenuItem::action("Open Folder…", OpenFolder),
                MenuItem::separator(),
                MenuItem::action("Save", SaveFile),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::separator(),
                MenuItem::action("Exit", Quit),
            ],
        ),
        menu(
            "Edit",
            vec![
                MenuItem::action("Undo", Undo),
                MenuItem::action("Redo", Redo),
                MenuItem::separator(),
                MenuItem::action("Cut", Cut),
                MenuItem::action("Copy", Copy),
                MenuItem::action("Paste", Paste),
                MenuItem::action("Select All", SelectAll),
                MenuItem::separator(),
                MenuItem::action("Find", Search),
                MenuItem::action("Find in Files", FindInFiles),
                MenuItem::action("Command Palette…", OpenPalette),
                MenuItem::action("Go to Symbol…", GoToSymbol),
                MenuItem::action("Format Document", FormatDocument),
            ],
        ),
        menu(
            "Run",
            vec![
                MenuItem::action("Run Script", RunScript),
                MenuItem::action("Run Line or Selection", RunSelection),
                MenuItem::action("Stop", StopRun),
                MenuItem::action("Restart Session", RestartSession),
                MenuItem::separator(),
                MenuItem::action("Toggle Pipe X-Ray", TogglePipeTrace),
                MenuItem::separator(),
                MenuItem::action("Copy Console Output", CopyConsole),
                MenuItem::action("Clear Console", ClearConsole),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Genome Browser", OpenGenomeBrowser),
                MenuItem::action("Bio API Client", OpenApiClient),
                MenuItem::separator(),
                MenuItem::action("Standard Layout (4-Pane)", ModeSimple),
                MenuItem::action("Workbench Layout (All Tools)", ModeWorkbench),
                MenuItem::action("Analysis Layout", ModeAnalysis),
                MenuItem::action("Focus Layout", ModeFocus),
                MenuItem::separator(),
                MenuItem::action("Light Theme", ThemeLight),
                MenuItem::action("Dark Theme", ThemeDark),
                MenuItem::action("Match System Theme", ThemeSystem),
                MenuItem::separator(),
                MenuItem::action("Clear Tables and Plots", ClearResults),
            ],
        ),
        menu(
            "Help",
            vec![
                MenuItem::action("Keyboard Shortcuts & Guide", ShowShortcuts),
                MenuItem::action("About BioLang Studio", ShowAbout),
            ],
        ),
    ]
}

/// Tables and plots kept in the results panel. They stay across runs, as a
/// plot history; the oldest go first.
const MAX_RESULTS: usize = 40;

/// Console lines kept. Older output scrolls away, as in a terminal.
const MAX_CONSOLE_LINES: usize = 5_000;

pub const STARTER: &str = "# BioLang Studio\n# F5 runs this script. Ctrl+Enter runs the statement under the cursor\n# (or the selection) and moves on, so you can step through it.\n# The session keeps its variables, so the REPL below can carry on.\n\nlet seq = dna\"ATGCGATCGATCGTAGCTAGCTAGCATCG\"\nprintln(f\"GC content: {gc_content(seq)}\")\n\nlet genes = table([\n  {gene: \"TP53\", chrom: \"chr17\", length: 19149},\n  {gene: \"BRCA1\", chrom: \"chr17\", length: 81189},\n  {gene: \"EGFR\", chrom: \"chr7\", length: 188307},\n])\n\ngenes |> filter(|row| row.length > 50000)\n";

pub struct Studio {
    focus: FocusHandle,
    menu_bar: Entity<AppMenuBar>,
    repl: Entity<InputState>,
    session: Session,

    sidebar: SidebarTab,
    layout: LayoutMode,
    search_input: Entity<InputState>,
    search_case: bool,
    search_results: crate::search::SearchResults,
    /// Monotonic generation counters to drop stale background completions.
    search_gen: u64,
    git_gen: u64,
    genome_gen: u64,
    palette_open: bool,
    palette_input: Entity<InputState>,
    palette_selected: usize,
    help_modal: Option<HelpModal>,
    /// Last surfaced error, shown in a persistent dismissible banner above the
    /// status bar so failures are never overwritten silently.
    last_error: Option<SharedString>,
    help_search: Entity<InputState>,
    /// The builtin whose details are shown under the help list, by name.
    help_selected: Option<String>,
    workspace: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    entries: Vec<Entry>,
    git_status: crate::git_panel::GitStatus,
    git_selected: Option<(String, bool)>,
    git_diff: String,
    git_commit_input: Entity<InputState>,

    /// The tabs in the centre, and which one is showing.
    docs: Vec<Doc>,
    active: usize,
    next_doc: usize,

    console: Vec<ConsoleLine>,
    /// Output that has not reached a newline yet.
    console_partial: String,
    console_scroll: ScrollHandle,
    /// Lines dropped from the front of the console so far, so a line keeps
    /// the same identity as older ones scroll away.
    console_dropped: u64,
    /// One selection across every console line, so a drag can span lines.
    console_selection: gpui_kit::base::TextSelectionHandle,
    history: crate::history::History,
    bottom_tab: BottomTab,
    terminal: crate::terminal::Terminal,
    term_input: Entity<InputState>,
    term_lines: Vec<ConsoleLine>,
    term_scroll: ScrollHandle,
    term_cwd: PathBuf,
    term_running: bool,
    term_history: crate::history::History,

    variables: Vec<Variable>,
    /// The same live session variables (including table columns & record keys),
    /// shared with the editors' completion, hover, and definition providers.
    known_variables: std::rc::Rc<std::cell::RefCell<Vec<Variable>>>,
    /// Active workspace root shared with editor LSP definition providers for
    /// cross-file Go-to-Definition.
    known_workspace: std::rc::Rc<std::cell::RefCell<Option<PathBuf>>>,
    inspector: InspectorTab,
    /// Collect per-stage `|>` metrics on each run.
    trace_pipes: bool,
    /// Pipe stages from the most recent traced run.
    pipe_stages: Vec<crate::pipe_xray::StageView>,
    /// Chronological provenance log of runs in this session.
    run_history: crate::run_history::RunHistory,
    /// Whether the active run came from a full script (replacing prior Pipe X-Ray
    /// stages even if the script had no pipes).
    last_run_was_script: bool,
    results: Vec<Shown>,
    /// Results received but not yet given UI state, which needs a window.
    pending: Vec<ResultView>,
    selected_result: usize,
    /// Export resolution preset for `Copy PNG` and `Save PNG…`.
    png_preset: crate::plot_export::ScalePreset,
    /// `(doc_id, cell_id)` when the current session run belongs to a notebook cell.
    active_cell: Option<(usize, usize)>,
    /// `doc_id` when the current session run was launched from a Bio API Client tab.
    active_api_doc: Option<usize>,
    /// Remaining notebook cells queued by `Run All`.
    cell_queue: VecDeque<(usize, usize)>,
    /// Monotonic execution counter shown as `[1]`, `[2]` on notebook cells.
    next_exec_count: usize,

    /// True while restoring a saved workspace on startup (suppresses
    /// redundant intermediate writes to `workspace.json`).
    restoring_workspace: bool,
    running: bool,
    status: SharedString,
    /// Give the editor focus on the next frame. Key bindings dispatch from the
    /// focused element, so something must hold focus from the first frame, and
    /// a focus request made before an element has been laid out does not stick.
    focus_editor: bool,

    _pump: Task<()>,
    _term_pump: Task<()>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone)]
struct ConsoleLine {
    text: SharedString,
    kind: LineKind,
}

#[derive(Clone, Copy, PartialEq)]
enum LineKind {
    Output,
    Input,
    Warning,
    Error,
    Note,
}

/// The tabs of the left pane.
#[derive(Clone, Copy, PartialEq)]
enum SidebarTab {
    Files,
    Search,
    Examples,
    Help,
    Git,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HelpModal {
    Shortcuts,
    About,
}

/// Workspace panel arrangements.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutMode {
    /// Calm 4-pane default: Files/Examples/Help + Editor/Console + Variables/X-Ray + Results.
    Simple,
    /// Full workbench: adds Search & Git in sidebar, Run Command tab, History tab, and API Client button.
    Workbench,
    /// Editor/Console + wide Inspector/Results (sidebar hidden).
    Analysis,
    /// Full-width Editor/Console (both sidebars hidden).
    Focus,
}

impl LayoutMode {
    fn label(self) -> &'static str {
        match self {
            Self::Simple => "Standard",
            Self::Workbench => "Workbench",
            Self::Analysis => "Analysis",
            Self::Focus => "Focus",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Simple => "standard",
            Self::Workbench => "workbench",
            Self::Analysis => "analysis",
            Self::Focus => "focus",
        }
    }

    fn from_word(word: &str) -> Self {
        match word.trim() {
            "workbench" => Self::Workbench,
            "analysis" => Self::Analysis,
            "focus" => Self::Focus,
            _ => Self::Simple,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Simple => Self::Workbench,
            Self::Workbench => Self::Analysis,
            Self::Analysis => Self::Focus,
            Self::Focus => Self::Simple,
        }
    }

    fn shows_extra_tools(self) -> bool {
        matches!(self, Self::Workbench)
    }
}

/// The tabs of the top-right inspector pane.
#[derive(Clone, Copy, PartialEq)]
enum InspectorTab {
    Variables,
    PipeXRay,
    History,
}

/// The tabs of the bottom console/terminal pane.
#[derive(Clone, Copy, PartialEq)]
enum BottomTab {
    Console,
    Terminal,
}

impl SidebarTab {
    /// In display order; a tab's position here is its index in the tab bar.
    const ALL: [Self; 5] = [
        Self::Files,
        Self::Search,
        Self::Examples,
        Self::Help,
        Self::Git,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Search => "Search",
            Self::Examples => "Examples",
            Self::Help => "Help",
            Self::Git => "Git",
        }
    }

    /// The word this tab is saved under.
    fn word(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Search => "search",
            Self::Examples => "examples",
            Self::Help => "help",
            Self::Git => "git",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.word() == word)
    }
}

/// One tab in the centre: a script being edited or a file being viewed.
struct Doc {
    /// Stable for the life of the tab; positions change as tabs close.
    id: usize,
    path: Option<PathBuf>,
    /// What the tab is called while it has no path.
    name: String,
    kind: DocKind,
}

enum DocKind {
    Script {
        editor: Entity<EditorState>,
        dirty: bool,
        _changes: Subscription,
    },
    Notebook(NotebookState),
    Genome(GenomeState),
    ApiClient(ApiClientState),
    Table {
        /// File format when opened from disk; `None` for a session result
        /// table popped into its own centre tab.
        format: Option<viewer::Format>,
        pane: TablePane,
        /// 0-based starting row index of this page inside the file.
        offset: usize,
        /// The file has more rows after this page.
        truncated: bool,
    },
    Image(Arc<Image>),
}

struct NotebookState {
    front_matter: Option<String>,
    cells: Vec<NbCell>,
    selected: usize,
    next_cell_id: usize,
    dirty: bool,
}

struct NbCell {
    id: usize,
    kind: crate::notebook::CellKind,
    editor: Entity<EditorState>,
    /// For Markdown cells: true while editing raw Markdown, false when previewing.
    editing: bool,
    output: Vec<ConsoleLine>,
    partial: String,
    results: Vec<Shown>,
    pending: Vec<ResultView>,
    exec_count: Option<usize>,
    elapsed: Option<String>,
    failed: bool,
    _changes: Subscription,
}

impl NbCell {
    fn push_output(&mut self, text: &str) {
        self.partial.push_str(text);
        while let Some(newline) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=newline).collect();
            self.output.push(ConsoleLine {
                text: line.trim_end_matches(['\n', '\r']).to_string().into(),
                kind: LineKind::Output,
            });
        }
    }

    fn flush_partial(&mut self) {
        if !self.partial.is_empty() {
            let line = std::mem::take(&mut self.partial);
            self.output.push(ConsoleLine {
                text: line.into(),
                kind: LineKind::Output,
            });
        }
    }
}

#[derive(Clone)]
struct InspectedFeature {
    title: String,
    detail: String,
    region: crate::genome::Region,
}

struct GenomeState {
    region: crate::genome::Region,
    region_input: Entity<InputState>,
    tracks: Vec<crate::genome::TrackData>,
    selected: Option<InspectedFeature>,
    _submit: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApiClientMode {
    BioDb,
    RawHttp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApiReqTab {
    Params,
    Headers,
    Body,
    Source,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApiRespTab {
    Table,
    Pretty,
    Raw,
}

struct ApiResponseState {
    ok: bool,
    status_badge: String,
    elapsed: String,
    size_label: String,
    raw_output: String,
    pretty_output: String,
    error: Option<String>,
    table: Option<TablePane>,
    pending_table: Option<Arc<TableView>>,
}

struct ApiClientState {
    mode: ApiClientMode,
    req_tab: ApiReqTab,
    resp_tab: ApiRespTab,
    service: &'static str,
    endpoint_index: usize,
    param_inputs: Vec<Entity<InputState>>,
    var_input: Entity<InputState>,
    http_method: crate::api_client::HttpMethod,
    http_url: Entity<InputState>,
    header_rows: Vec<(Entity<InputState>, Entity<InputState>)>,
    http_body: Entity<EditorState>,
    response: Option<ApiResponseState>,
    _subs: Vec<Subscription>,
}

impl Doc {
    fn title(&self) -> String {
        match &self.path {
            Some(path) => file_name(path),
            None => self.name.clone(),
        }
    }

    fn is_dirty(&self) -> bool {
        match &self.kind {
            DocKind::Script { dirty, .. } => *dirty,
            DocKind::Notebook(nb) => nb.dirty,
            DocKind::Genome(_)
            | DocKind::ApiClient(_)
            | DocKind::Table { .. }
            | DocKind::Image(_) => false,
        }
    }

    fn is_saveable(&self) -> bool {
        matches!(self.kind, DocKind::Script { .. } | DocKind::Notebook(_))
    }

    fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.kind {
            DocKind::Script { editor, .. } => Some(editor),
            DocKind::Notebook(_)
            | DocKind::Genome(_)
            | DocKind::ApiClient(_)
            | DocKind::Table { .. }
            | DocKind::Image(_) => None,
        }
    }
}

/// A result with the UI state built for it.
enum Shown {
    Table(TablePane),
    Plot {
        image: Arc<Image>,
        /// The source, kept for export.
        svg: Arc<str>,
    },
}

#[derive(Clone, Copy)]
enum PlotFile {
    Svg,
    Png,
}

/// A table on screen: the grid and the filter box above it.
struct TablePane {
    view: Arc<TableView>,
    state: Entity<TableState<Grid>>,
    filter: Entity<InputState>,
    _changes: Subscription,
}

impl Studio {
    pub fn new(
        targets: Vec<PathBuf>,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let repl = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Evaluate BioLang in this session, then Enter")
        });

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find in workspace…"));
        let palette_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Type a command, tab, or file name…")
        });
        let help_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search builtins"));
        let git_commit_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Commit message"));
        let term_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Run shell command (samtools, bl, git, ...)")
        });

        let (session, mut events) = Session::start();
        // Events are taken in batches so a script that prints in a tight loop
        // costs one repaint per batch rather than one per line.
        let pump = cx.spawn(async move |this, cx| {
            let mut batches = (&mut events).ready_chunks(512);
            while let Some(batch) = batches.next().await {
                let alive = this.update(cx, |this, cx| {
                    for event in batch {
                        this.on_event(event, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let (terminal, mut term_events) = crate::terminal::Terminal::start();
        let term_pump = cx.spawn(async move |this, cx| {
            let mut batches = (&mut term_events).ready_chunks(256);
            while let Some(batch) = batches.next().await {
                let alive = this.update(cx, |this, cx| {
                    for event in batch {
                        this.on_term_event(event, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let subscriptions = vec![
            // Typing in the help search changes which builtins are listed.
            cx.subscribe_in(&help_search, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&search_input, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_workspace_search(cx);
                }
            }),
            cx.subscribe_in(&palette_input, window, |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        this.palette_selected = 0;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        this.execute_palette_selected(window, cx);
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(&repl, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_repl(window, cx);
                }
            }),
            cx.subscribe_in(&term_input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_terminal(window, cx);
                }
            }),
        ];

        let saved_workspace = crate::settings::load_workspace();

        let mut studio = Self {
            focus: cx.focus_handle(),
            menu_bar: AppMenuBar::new(cx),
            repl,
            session,
            sidebar: crate::settings::load_sidebar()
                .and_then(|word| SidebarTab::from_word(&word))
                .unwrap_or(SidebarTab::Files),
            layout: LayoutMode::from_word(&saved_workspace.layout),
            search_input,
            search_case: false,
            search_results: crate::search::SearchResults::default(),
            search_gen: 0,
            git_gen: 0,
            genome_gen: 0,
            palette_open: false,
            palette_input,
            palette_selected: 0,
            help_modal: None,
            last_error: None,
            help_search,
            help_selected: None,
            workspace: None,
            expanded: HashSet::new(),
            entries: Vec::new(),
            git_status: crate::git_panel::GitStatus::default(),
            git_selected: None,
            git_diff: String::new(),
            git_commit_input,
            docs: Vec::new(),
            active: 0,
            next_doc: 0,
            console: Vec::new(),
            console_partial: String::new(),
            console_scroll: ScrollHandle::new(),
            console_dropped: 0,
            console_selection: gpui_kit::base::TextSelectionHandle::new("", cx),
            history: crate::history::History::load(),
            bottom_tab: BottomTab::Console,
            terminal,
            term_input,
            term_lines: Vec::new(),
            term_scroll: ScrollHandle::new(),
            term_cwd: std::env::current_dir().unwrap_or_default(),
            term_running: false,
            term_history: crate::history::History::default(),
            variables: Vec::new(),
            known_variables: Default::default(),
            known_workspace: Default::default(),
            inspector: InspectorTab::Variables,
            trace_pipes: saved_workspace.trace_pipes,
            pipe_stages: Vec::new(),
            run_history: crate::run_history::RunHistory::new(),
            last_run_was_script: false,
            results: Vec::new(),
            pending: Vec::new(),
            selected_result: 0,
            png_preset: crate::plot_export::ScalePreset::Retina2x,
            active_cell: None,
            active_api_doc: None,
            cell_queue: VecDeque::new(),
            next_exec_count: 1,
            restoring_workspace: true,
            running: false,
            focus_editor: true,
            status: "Ready".into(),
            _pump: pump,
            _term_pump: term_pump,
            _subscriptions: subscriptions,
        };

        // Closing the window with unsaved changes asks first. The close is
        // refused here and carried out once every changed tab is settled.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(this) = weak.upgrade() else {
                return true;
            };
            if !this.read(cx).docs.iter().any(Doc::is_dirty) {
                this.read(cx).persist_workspace();
                return true;
            }
            this.update(cx, |this, cx| this.close_window(window, cx));
            false
        });

        if targets.is_empty() {
            if let Some(dir) = saved_workspace.workspace.filter(|dir| dir.is_dir()) {
                studio.set_workspace(dir, cx);
            }
            for tab in &saved_workspace.open_tabs {
                if tab.path.is_file() {
                    studio.open_path(&tab.path, tab.as_text, window, cx);
                }
            }
            if let Some(active_path) = saved_workspace.active_tab {
                if let Some(index) = studio
                    .docs
                    .iter()
                    .position(|doc| doc.path.as_deref() == Some(active_path.as_path()))
                {
                    studio.activate(index, cx);
                }
            }
        } else {
            for path in targets {
                if path.is_dir() {
                    if studio.workspace.is_none() {
                        studio.set_workspace(path, cx);
                    }
                } else if path.is_file() {
                    if studio.workspace.is_none() {
                        if let Some(parent) = path.parent() {
                            studio.set_workspace(parent.to_path_buf(), cx);
                        }
                    }
                    studio.open_path(&path, false, window, cx);
                }
            }
        }
        studio.restoring_workspace = false;
        if studio.docs.is_empty() {
            studio.add_script(None, "untitled", STARTER, window, cx);
        }
        if run {
            studio.run_active(cx);
        }
        studio
    }

    // ---- rendering -------------------------------------------------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self
            .active_doc()
            .map(|doc| doc.title())
            .unwrap_or_default();
        let show_workbench = self.layout.shows_extra_tools();

        h_flex()
            .h(px(36.))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar)
            .child(self.menu_bar.clone())
            .child(div().flex_1().text_center().text_sm().child(title))
            .when(show_workbench, |bar| {
                bar.child(
                    Button::new("toolbar-api-client")
                        .small()
                        .ghost()
                        .label("API Client")
                        .tooltip("Open the Bio API Client (Bio Databases + Raw HTTP)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_api_client(&OpenApiClient, window, cx)
                        })),
                )
            })
            .child(
                Button::new("palette-open")
                    .small()
                    .ghost()
                    .label("Commands…")
                    .tooltip(format!(
                        "Open Command Palette & Quick Open ({})",
                        primary_shortcut("Shift+P")
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_palette(&OpenPalette, window, cx)
                    })),
            )
            .child(
                Button::new("layout-toggle")
                    .small()
                    .ghost()
                    .label(self.layout.label())
                    .tooltip("Cycle layout: Standard (4-pane) → Workbench (all tools) → Analysis → Focus")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_layout(this.layout.next(), cx)
                    })),
            )
            .child(
                Button::new("pipe-xray-toggle")
                    .small()
                    .ghost()
                    .label(if self.trace_pipes {
                        "X-Ray: On"
                    } else {
                        "X-Ray: Off"
                    })
                    .tooltip("Toggle Pipe X-Ray per-stage |> row counts and timings")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_pipe_trace(&TogglePipeTrace, window, cx)
                    })),
            )
            .when(self.running, |bar| {
                bar.child(
                    Button::new("stop")
                        .small()
                        .danger()
                        .label("■ Stop  Shift+F5")
                        .tooltip("Stop the running BioLang script (Shift+F5)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.stop_run(&StopRun, window, cx)
                        })),
                )
            })
    }

    fn render_help_modal(&self, kind: HelpModal, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let border = theme.border;
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();

        let (title, body) = match kind {
            HelpModal::Shortcuts => {
                let rows = vec![
                    ("Run script / all cells", "F5".to_string()),
                    ("Run selection / step statement", primary_shortcut("Enter")),
                    ("Stop running script", "Shift+F5".to_string()),
                    ("Command Palette & Quick Open", primary_shortcut("Shift+P")),
                    ("Find in workspace files", primary_shortcut("Shift+F")),
                    ("Go to definition", format!("F12 / {}+Click", primary_mod())),
                    ("Hover documentation", primary_shortcut("K")),
                    ("Autocomplete", "Ctrl+Space".to_string()),
                    ("Format document", "Shift+Alt+F".to_string()),
                    ("Save / Open / Open Folder", format!("{} / {} / {}", primary_shortcut("S"), primary_shortcut("O"), primary_shortcut("Shift+O"))),
                    ("New file / Close tab", format!("{} / {}", primary_shortcut("N"), primary_shortcut("W"))),
                    ("Clear console", primary_shortcut("L")),
                ];
                let list = v_flex()
                    .gap_1p5()
                    .children(rows.into_iter().map(|(action, key)| {
                        h_flex()
                            .justify_between()
                            .gap_4()
                            .text_sm()
                            .child(action)
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(muted)
                                    .child(key),
                            )
                    }))
                    .child(
                        div()
                            .pt_2()
                            .mt_2()
                            .border_t_1()
                            .border_color(border)
                            .text_xs()
                            .text_color(muted)
                            .child("Getting started: open Examples in the left sidebar or use File → New Bio Project… to scaffold a runnable genomics workspace. Switch layouts in the top-right bar to reveal Workbench tools (Git, Search, Run Command, History, Bio API Client)."),
                    )
                    .into_any_element();
                ("Keyboard Shortcuts & Getting Started", list)
            }
            HelpModal::About => {
                let info = v_flex()
                    .gap_2()
                    .text_sm()
                    .child("BioLang Studio — Native GPUI desktop IDE for BioLang.")
                    .child(
                        div()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(format!(
                                "Studio v{} · BioLang v1.7.2 · Embedded native session",
                                env!("CARGO_PKG_VERSION")
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Includes Pipe X-Ray, Bio File Viewer (VCF/BED/GFF/FASTA/FASTQ/SAM/BAM/bigWig), Column Stats & Scatter/Volcano Quick-Plots, .bln Notebooks, Multi-Track Genome Browser, and Bio API Client."),
                    )
                    .into_any_element();
                ("About BioLang Studio", info)
            }
        };

        div()
            .id("help-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::black().opacity(0.35))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.help_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("help-modal-card")
                    .w(px(520.))
                    .rounded_lg()
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        h_flex()
                            .px_4()
                            .py_2()
                            .justify_between()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                Button::new("help-modal-close")
                                    .small()
                                    .ghost()
                                    .label("×")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.help_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(div().p_4().child(body)),
            )
    }

    fn render_error_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let message = self.last_error.clone()?;
        let danger = cx.theme().danger;
        Some(
            h_flex()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(danger.opacity(0.5))
                .bg(danger.opacity(0.12))
                .text_xs()
                .text_color(danger)
                .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Error:"))
                .child(div().flex_1().min_w_0().truncate().child(message))
                .child(
                    Button::new("dismiss-error")
                        .small()
                        .ghost()
                        .label("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.last_error = None;
                            cx.notify();
                        })),
                ),
        )
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = self
            .workspace
            .as_ref()
            .map(|root| root.display().to_string())
            .unwrap_or_default();
        h_flex()
            .h(px(24.))
            .px_3()
            .gap_4()
            .items_center()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar)
            .child(self.status.clone())
            .child(div().flex_1())
            .child(folder)
    }
}


mod api_view;
mod genome_view;
mod grid_lsp;
mod inspector_results;
mod notebook_view;
mod palette_ops;
mod session_ops;
mod sidebar;
mod workspace;

pub use grid_lsp::Grid;
use grid_lsp::{format_filter_clause, uri_to_path, Completions};
impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.adopt_pending(window, cx);
        if self.focus_editor {
            // A viewer tab has nothing to type into; the window itself takes
            // focus so the key bindings still have somewhere to dispatch from.
            match self.active_editor() {
                Some(editor) => editor.update(cx, |editor, cx| editor.focus(window, cx)),
                None => self.focus.focus(window, cx),
            }
            // A request made before the first layout can be dropped, so keep
            // asking, one frame at a time, until something holds focus.
            if window.focused(cx).is_some() {
                self.focus_editor = false;
            } else {
                window.request_animation_frame();
            }
        }

        v_flex()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::run_script))
            .on_action(cx.listener(Self::save_file))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::new_notebook))
            .on_action(cx.listener(Self::new_bio_project))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::format_document))
            .on_action(cx.listener(Self::find_in_files))
            .on_action(cx.listener(Self::open_palette))
            .on_action(cx.listener(Self::go_to_symbol))
            .on_action(cx.listener(Self::close_palette))
            .on_action(cx.listener(Self::clear_console))
            .on_action(cx.listener(Self::clear_results))
            .on_action(cx.listener(Self::toggle_pipe_trace))
            .on_action(cx.listener(Self::open_genome_browser))
            .on_action(cx.listener(Self::open_api_client))
            .on_action(cx.listener(|this, _: &ShowShortcuts, _, cx| {
                this.help_modal = Some(HelpModal::Shortcuts);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowAbout, _, cx| {
                this.help_modal = Some(HelpModal::About);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ModeSimple, _, cx| {
                this.set_layout(LayoutMode::Simple, cx)
            }))
            .on_action(cx.listener(|this, _: &ModeWorkbench, _, cx| {
                this.set_layout(LayoutMode::Workbench, cx)
            }))
            .on_action(cx.listener(|this, _: &ModeAnalysis, _, cx| {
                this.set_layout(LayoutMode::Analysis, cx)
            }))
            .on_action(cx.listener(|this, _: &ModeFocus, _, cx| {
                this.set_layout(LayoutMode::Focus, cx)
            }))
            .on_action(cx.listener(Self::copy_console))
            .on_action(cx.listener(Self::stop_run))
            .on_action(cx.listener(Self::restart_session))
            .on_action(cx.listener(Self::run_selection))
            .on_action(cx.listener(|_, _: &ThemeLight, window, cx| {
                Self::set_theme(Some(ThemeMode::Light), window, cx)
            }))
            .on_action(cx.listener(|_, _: &ThemeDark, window, cx| {
                Self::set_theme(Some(ThemeMode::Dark), window, cx)
            }))
            .on_action(cx.listener(|_, _: &ThemeSystem, window, cx| {
                Self::set_theme(None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.close_window(window, cx)
            }))
            .child(self.render_toolbar(cx))
            .child(
                div().flex_1().min_h_0().child(match self.layout {
                    LayoutMode::Simple | LayoutMode::Workbench => h_resizable("columns-workbench")
                        .child(
                            resizable_panel()
                                .size(px(260.))
                                .child(self.render_sidebar(cx)),
                        )
                        .child(
                            resizable_panel().child(
                                v_resizable("work")
                                    // Taken out of flow: a wide table would
                                    // otherwise count as this panel's natural
                                    // width and squeeze the panels beside it.
                                    .child(resizable_panel().child(
                                        div().size_full().relative().child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .child(self.render_documents(cx)),
                                        ),
                                    ))
                                    .child(
                                        resizable_panel()
                                            .size(px(260.))
                                            .child(self.render_bottom_pane(cx)),
                                    ),
                            ),
                        )
                        .child(
                            resizable_panel().size(px(460.)).child(
                                v_resizable("inspect")
                                    .child(
                                        resizable_panel()
                                            .size(px(240.))
                                            .child(self.render_inspector(cx)),
                                    )
                                    .child(resizable_panel().child(self.render_results(cx))),
                            ),
                        )
                        .into_any_element(),
                    LayoutMode::Analysis => h_resizable("columns-analysis")
                        .child(
                            resizable_panel().child(
                                v_resizable("work-analysis")
                                    .child(resizable_panel().child(
                                        div().size_full().relative().child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .child(self.render_documents(cx)),
                                        ),
                                    ))
                                    .child(
                                        resizable_panel()
                                            .size(px(240.))
                                            .child(self.render_bottom_pane(cx)),
                                    ),
                            ),
                        )
                        .child(
                            resizable_panel().size(px(560.)).child(
                                v_resizable("inspect-analysis")
                                    .child(
                                        resizable_panel()
                                            .size(px(240.))
                                            .child(self.render_inspector(cx)),
                                    )
                                    .child(resizable_panel().child(self.render_results(cx))),
                            ),
                        )
                        .into_any_element(),
                    LayoutMode::Focus => v_resizable("work-focus")
                        .child(resizable_panel().child(
                            div().size_full().relative().child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(self.render_documents(cx)),
                            ),
                        ))
                        .child(
                            resizable_panel()
                                .size(px(220.))
                                .child(self.render_bottom_pane(cx)),
                        )
                        .into_any_element(),
                }),
            )
            .when_some(self.render_error_banner(cx), |root, banner| root.child(banner))
            .child(self.render_status(cx))
            .when(self.palette_open, |root| {
                root.child(self.render_palette(cx))
            })
            .when_some(self.help_modal, |root, modal| {
                root.child(self.render_help_modal(modal, cx))
            })
    }
}

fn panel_heading(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .px_3()
        .py_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(text.into())
}

/// An image fitted inside its panel, on white: plots and figures are drawn
/// for a light page, and a dark panel behind them hides axis text.
///
/// The image is pinned to the panel's edges instead of sized as a flow child,
/// because a flow child keeps its aspect ratio by growing past the panel.
fn picture(image: &Arc<Image>, margin: f32) -> impl IntoElement {
    div()
        .size_full()
        .p(px(margin))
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
}

/// Image files larger than this are not decoded into a tab.
const MAX_IMAGE_BYTES: u64 = 50 * 1024 * 1024;

/// The image format of `path`, judged by extension, if the viewer shows it.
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

fn viewer_caption(
    format: viewer::Format,
    view: &TableView,
    offset: usize,
    shown: usize,
    truncated: bool,
) -> String {
    let columns = view.columns.len();
    let format = format.label();
    let mut caption = if offset > 0 || truncated {
        let start = offset + usize::from(!view.rows.is_empty());
        let end = offset + view.rows.len();
        let more = if truncated { " (more)" } else { "" };
        format!(
            "{format} · rows {}–{} × {columns} cols{more}",
            group_thousands(start),
            group_thousands(end)
        )
    } else {
        format!(
            "{format} · {} rows × {columns} cols",
            group_thousands(view.rows.len())
        )
    };
    if shown < view.rows.len() {
        caption.push_str(&format!(" · {} match the filter", group_thousands(shown)));
    }
    caption
}

fn table_caption(view: &TableView, shown: usize) -> String {
    let total = group_thousands(view.total_rows);
    let columns = view.columns.len();
    let mut caption = if view.rows.len() < view.total_rows {
        format!(
            "{total} rows × {columns} cols, showing the first {}",
            group_thousands(view.rows.len())
        )
    } else {
        format!("{total} rows × {columns} cols")
    };
    if shown < view.rows.len() {
        caption.push_str(&format!(" · {} match the filter", group_thousands(shown)));
    }
    caption
}

/// The editor position of UTF-8 byte `offset` in `source` (safe even if
/// `offset` falls mid-character). Columns count UTF-16 code units.
fn position_of(source: &str, offset: usize) -> Position {
    crate::offsets::position_of_byte(source, offset)
}

fn primary_mod() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

fn primary_shortcut(key: &str) -> String {
    format!("{}+{key}", primary_mod())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

