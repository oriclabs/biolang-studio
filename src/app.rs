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

    // ---- session ---------------------------------------------------------

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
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

    fn run_script(&mut self, _: &RunScript, _: &mut Window, cx: &mut Context<Self>) {
        self.run_active(cx);
    }

    /// Run the whole script (or all cells of a notebook) in the active tab.
    fn run_active(&mut self, cx: &mut Context<Self>) {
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
    fn run_selection(&mut self, _: &RunSelection, window: &mut Window, cx: &mut Context<Self>) {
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

    fn toggle_pipe_trace(&mut self, _: &TogglePipeTrace, _: &mut Window, cx: &mut Context<Self>) {
        self.trace_pipes = !self.trace_pipes;
        self.persist_workspace();
        self.status = if self.trace_pipes {
            "Pipe X-Ray enabled".into()
        } else {
            "Pipe X-Ray disabled".into()
        };
        cx.notify();
    }

    fn persist_workspace(&self) {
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

    fn jump_to_stage(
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

    fn stop_run(&mut self, _: &StopRun, _: &mut Window, cx: &mut Context<Self>) {
        self.cell_queue.clear();
        if self.running {
            self.session.stop();
            self.status = "Stopping…".into();
            cx.notify();
        }
    }

    fn restart_session(&mut self, _: &RestartSession, window: &mut Window, cx: &mut Context<Self>) {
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

    fn perform_restart_session(&mut self, cx: &mut Context<Self>) {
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

    fn report_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let msg = message.into();
        self.last_error = Some(msg.clone().into());
        self.status = msg.into();
        cx.notify();
    }

    // ---- command palette -------------------------------------------------

    fn open_palette(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_input.update(cx, |input, cx| {
            input.set_value("@", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn new_bio_project(&mut self, _: &NewBioProject, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_input.update(cx, |input, cx| {
            input.set_value("New Project:", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn scaffold_project(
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

    fn close_palette(&mut self, _: &ClosePalette, _: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette_open = false;
            self.focus_editor = true;
            cx.notify();
        }
    }

    fn palette_catalog(&self, cx: &App) -> Vec<crate::palette::PaletteItem> {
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

    fn palette_matches(&self, cx: &App) -> Vec<crate::palette::PaletteItem> {
        let query = self.palette_input.read(cx).value().to_string();
        crate::palette::filter(&self.palette_catalog(cx), &query)
    }

    fn palette_prev(&mut self, _: &PalettePrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.palette_selected > 0 {
            self.palette_selected -= 1;
            cx.notify();
        }
    }

    fn palette_next(&mut self, _: &PaletteNext, _: &mut Window, cx: &mut Context<Self>) {
        let len = self.palette_matches(cx).len();
        if len > 0 && self.palette_selected + 1 < len {
            self.palette_selected += 1;
            cx.notify();
        }
    }

    fn execute_palette_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.palette_matches(cx);
        let Some(item) = matches.get(self.palette_selected).cloned() else {
            self.palette_open = false;
            cx.notify();
            return;
        };
        self.execute_palette_item(item, window, cx);
    }

    fn execute_palette_item(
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

    fn run_repl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn history_previous(&mut self, _: &HistoryPrevious, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.repl.read(cx).value().to_string();
        if let Some(entry) = self.history.previous(&current).map(str::to_string) {
            self.repl
                .update(cx, |repl, cx| repl.set_value(entry, window, cx));
        }
    }

    fn history_next(&mut self, _: &HistoryNext, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.history.next().map(str::to_string) {
            self.repl
                .update(cx, |repl, cx| repl.set_value(entry, window, cx));
        }
    }

    // ---- terminal --------------------------------------------------------

    fn run_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn on_term_event(&mut self, event: crate::terminal::TermEvent, _cx: &mut Context<Self>) {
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

    fn push_term_line(&mut self, text: &str, kind: LineKind) {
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

    fn term_history_previous(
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

    fn term_history_next(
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

    fn start(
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

    fn rerun_history_record(&mut self, record: crate::run_history::RunRecord, cx: &mut Context<Self>) {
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

    fn export_run_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let script = self.run_history.export_script();
        self.add_script(None, "session_log.bl", &script, window, cx);
        self.status = "Exported session log to session_log.bl".into();
        cx.notify();
    }

    fn quick_plot_column(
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

    fn quick_scatter_plot(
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

    fn push_output(&mut self, text: &str) {
        self.console_partial.push_str(text);
        while let Some(newline) = self.console_partial.find('\n') {
            let line: String = self.console_partial.drain(..=newline).collect();
            self.push_line(line.trim_end_matches(['\n', '\r']), LineKind::Output);
        }
    }

    fn flush_partial(&mut self) {
        if !self.console_partial.is_empty() {
            let line = std::mem::take(&mut self.console_partial);
            self.push_line(&line, LineKind::Output);
        }
    }

    fn push_line(&mut self, text: &str, kind: LineKind) {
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

    // ---- files -----------------------------------------------------------

    fn set_workspace(&mut self, root: PathBuf, cx: &mut Context<Self>) {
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
    fn switch_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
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

    fn refresh_entries(&mut self, cx: &mut Context<Self>) {
        if let Some(root) = &self.workspace {
            self.entries = files::list(root, &self.expanded);
        }
        self.git_refresh(cx);
    }

    fn find_in_files(&mut self, _: &FindInFiles, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout != LayoutMode::Workbench {
            self.layout = LayoutMode::Workbench;
        }
        self.sidebar = SidebarTab::Search;
        crate::settings::save_sidebar(self.sidebar.word());
        self.search_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn run_workspace_search(&mut self, cx: &mut Context<Self>) {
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

    fn open_search_match(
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

    fn set_layout(&mut self, layout: LayoutMode, cx: &mut Context<Self>) {
        self.layout = layout;
        self.persist_workspace();
        self.status = format!("Layout: {}", layout.label()).into();
        cx.notify();
    }

    fn run_variable_helper(&mut self, expr: String, cx: &mut Context<Self>) {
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

    fn git_refresh(&mut self, cx: &mut Context<Self>) {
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

    fn git_select(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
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

    fn git_toggle_stage(&mut self, path: &str, currently_staged: bool, cx: &mut Context<Self>) {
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

    fn git_stage_all(&mut self, cx: &mut Context<Self>) {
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

    fn git_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn click_entry(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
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

    fn active_doc(&self) -> Option<&Doc> {
        self.docs.get(self.active)
    }

    fn active_editor(&self) -> Option<Entity<EditorState>> {
        self.active_doc()?.editor().cloned()
    }

    fn active_path(&self) -> Option<PathBuf> {
        self.active_doc()?.path.clone()
    }

    fn doc_index(&self, id: usize) -> Option<usize> {
        self.docs.iter().position(|doc| doc.id == id)
    }

    fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = index;
        self.focus_editor = true;
        self.persist_workspace();
        cx.notify();
    }

    fn push_doc(&mut self, path: Option<PathBuf>, name: &str, kind: DocKind) {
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
    fn add_script(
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
    fn refresh_diagnostics(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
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

    fn mark_dirty(&mut self, id: usize, cx: &mut Context<Self>) {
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

    // ---- bio api client --------------------------------------------------

    fn open_api_client(&mut self, _: &OpenApiClient, window: &mut Window, cx: &mut Context<Self>) {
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

    fn api_add_header(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn api_remove_header(&mut self, doc_id: usize, row_ix: usize, cx: &mut Context<Self>) {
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

    fn api_format_body_json(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn build_api_param_inputs(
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

    fn api_select_endpoint(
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

    fn api_generated_code(&self, state: &ApiClientState, cx: &App) -> String {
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

    fn api_run(&mut self, doc_id: usize, cx: &mut Context<Self>) {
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

    fn api_insert_script(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    // ---- genome browser --------------------------------------------------

    fn open_genome_browser(
        &mut self,
        _: &OpenGenomeBrowser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self
            .docs
            .iter()
            .position(|doc| matches!(doc.kind, DocKind::Genome(_)))
        {
            self.activate(index, cx);
            return;
        }
        let default_region = crate::genome::Region::new("chr1", 1, 50_000);
        self.create_genome_tab(default_region, Vec::new(), window, cx);
    }

    fn open_in_genome_browser(
        &mut self,
        path: PathBuf,
        format: viewer::Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::genome::is_track_format(format) {
            return;
        }
        if let Some(index) = self
            .docs
            .iter()
            .position(|doc| matches!(doc.kind, DocKind::Genome(_)))
        {
            let doc_id = self.docs[index].id;
            self.activate(index, cx);
            self.genome_add_track(doc_id, path, format, window, cx);
            return;
        }
        let default_region = crate::genome::Region::new("chr1", 1, 50_000);
        self.create_genome_tab(default_region, Vec::new(), window, cx);
        let doc_id = self.docs[self.active].id;
        self.genome_add_track(doc_id, path, format, window, cx);
    }

    fn create_genome_tab(
        &mut self,
        region: crate::genome::Region,
        tracks: Vec<crate::genome::TrackData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc_id = self.next_doc;
        let region_text = region.format();
        let region_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("chr17:7,661,779-7,687,538")
                .default_value(region_text)
        });
        let submit = cx.subscribe_in(
            &region_input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.genome_go_from_input(doc_id, window, cx);
                }
            },
        );
        self.push_doc(
            None,
            "Genome Browser",
            DocKind::Genome(GenomeState {
                region,
                region_input,
                tracks,
                selected: None,
                _submit: submit,
            }),
        );
        self.status = "Genome Browser opened".into();
        cx.notify();
    }

    fn genome_add_track_prompt(
        &mut self,
        doc_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add genomic track (BED, GFF, VCF, SAM, BAM, bigWig)".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    for path in paths {
                        if let Some(format) = viewer::Format::of(&path) {
                            if crate::genome::is_track_format(format) {
                                this.genome_add_track(doc_id, path, format, window, cx);
                            } else {
                                this.status = format!(
                                    "{} is not a genomic track format",
                                    file_name(&path)
                                )
                                .into();
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn genome_add_track(
        &mut self,
        doc_id: usize,
        path: PathBuf,
        format: viewer::Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let (was_empty, existing_region, already_present) = match &self.docs[idx].kind {
            DocKind::Genome(g) => (
                g.tracks.is_empty(),
                g.region.clone(),
                g.tracks.iter().any(|t| t.path == path),
            ),
            _ => return,
        };
        if already_present {
            self.status = format!("Track {} is already loaded", file_name(&path)).into();
            cx.notify();
            return;
        }
        let display_name = file_name(&path);
        self.status = format!("Loading track {display_name}…").into();
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let region = if was_empty {
                crate::genome::detect_initial_region(&path, format).unwrap_or(existing_region)
            } else {
                existing_region
            };
            let track = crate::genome::load_track(&path, format, &region);
            (region, track)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (region, result) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(idx) = this.doc_index(doc_id) else {
                    return;
                };
                match result {
                    Ok(track) => {
                        let name = track.name.clone();
                        if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                            if !g.tracks.iter().any(|t| t.path == track.path) {
                                if was_empty && g.tracks.is_empty() {
                                    g.region = region.clone();
                                    let text = region.format();
                                    g.region_input
                                        .update(cx, |input, cx| input.set_value(text, window, cx));
                                }
                                g.tracks.push(track);
                            }
                        }
                        this.status = format!("Added track {name}").into();
                    }
                    Err(error) => {
                        this.report_error(format!("Cannot load {display_name}: {error}"), cx);
                        return;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn genome_remove_track(&mut self, doc_id: usize, track_index: usize, cx: &mut Context<Self>) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        if let DocKind::Genome(g) = &mut self.docs[idx].kind {
            if track_index < g.tracks.len() {
                g.tracks.remove(track_index);
                cx.notify();
            }
        }
    }

    fn genome_go_from_input(
        &mut self,
        doc_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let text = match &self.docs[idx].kind {
            DocKind::Genome(g) => g.region_input.read(cx).value().to_string(),
            _ => return,
        };
        match crate::genome::Region::parse(&text) {
            Ok(region) => self.genome_go(doc_id, region, window, cx),
            Err(error) => {
                self.status = error.into();
                cx.notify();
            }
        }
    }

    fn genome_go(
        &mut self,
        doc_id: usize,
        region: crate::genome::Region,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.doc_index(doc_id) else {
            return;
        };
        let specs: Vec<(PathBuf, viewer::Format)> = match &self.docs[idx].kind {
            DocKind::Genome(g) => g.tracks.iter().map(|t| (t.path.clone(), t.format)).collect(),
            _ => return,
        };
        self.genome_gen += 1;
        let gen = self.genome_gen;
        let formatted = region.format();
        if let DocKind::Genome(g) = &mut self.docs[idx].kind {
            g.region = region.clone();
            g.region_input
                .update(cx, |input, cx| input.set_value(formatted.clone(), window, cx));
        }
        if specs.is_empty() {
            self.status = format!("Viewing {formatted}").into();
            cx.notify();
            return;
        }
        self.status = format!("Loading {formatted}…").into();
        cx.notify();

        let region_bg = region.clone();
        let task = cx.background_executor().spawn(async move {
            let mut reloaded = Vec::with_capacity(specs.len());
            let mut last_err = None;
            for (path, format) in specs {
                match crate::genome::load_track(&path, format, &region_bg) {
                    Ok(track) => reloaded.push(track),
                    Err(error) => last_err = Some(error),
                }
            }
            (reloaded, last_err)
        });
        cx.spawn(async move |this, cx| {
            let (reloaded, last_err) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.genome_gen != gen {
                    return;
                }
                if let Some(idx) = this.doc_index(doc_id) {
                    if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                        g.region = region;
                        g.tracks = reloaded;
                    }
                }
                this.status = match last_err {
                    Some(error) => format!("{formatted} (error: {error})").into(),
                    None => format!("Viewing {formatted}").into(),
                };
                cx.notify();
            });
        })
        .detach();
    }

    // ---- notebooks -------------------------------------------------------

    fn build_nb_cell(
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

    fn add_notebook(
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

    fn nb_cell_mut(&mut self, doc_id: usize, cell_id: usize) -> Option<&mut NbCell> {
        let idx = self.doc_index(doc_id)?;
        let DocKind::Notebook(nb) = &mut self.docs[idx].kind else {
            return None;
        };
        nb.cells.iter_mut().find(|c| c.id == cell_id)
    }

    fn nb_cell_hides_output(&self, doc_id: usize, cell_id: usize, cx: &App) -> bool {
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

    fn nb_collect_doc(&self, doc_id: usize, cx: &App) -> Option<crate::notebook::NotebookDoc> {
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

    fn run_notebook_cell(&mut self, doc_id: usize, cell_id: usize, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.cell_queue.clear();
        self.launch_notebook_cell(doc_id, cell_id, cx);
    }

    fn run_all_notebook_cells(&mut self, doc_id: usize, cx: &mut Context<Self>) {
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

    fn launch_notebook_cell(&mut self, doc_id: usize, cell_id: usize, cx: &mut Context<Self>) {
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

    fn nb_insert_cell(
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

    fn nb_delete_cell(&mut self, doc_id: usize, cell_id: usize, cx: &mut Context<Self>) {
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

    fn nb_move_cell(&mut self, doc_id: usize, cell_id: usize, delta: isize, cx: &mut Context<Self>) {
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

    fn nb_clear_outputs(&mut self, doc_id: usize, cx: &mut Context<Self>) {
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

    fn nb_export_script(&mut self, doc_id: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Open `path` in a tab, or show the tab that already has it. Tabular
    /// formats open in the viewer unless `as_text` asks for the editor.
    fn open_path(&mut self, path: &Path, as_text: bool, window: &mut Window, cx: &mut Context<Self>) {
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
    fn open_example(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_doc().map(|doc| doc.id) {
            self.close_doc(id, false, window, cx);
        }
    }

    /// Close the window, settling tabs with unsaved changes one at a time.
    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.docs.iter().find(|doc| doc.is_dirty()).map(|doc| doc.id) {
            Some(id) => self.close_doc(id, true, window, cx),
            None => window.remove_window(),
        }
    }

    /// Close a tab, asking first if it has unsaved changes. With
    /// `closing_window`, carry on closing the window afterwards.
    fn close_doc(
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

    fn remove_doc(&mut self, id: usize, cx: &mut Context<Self>) {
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

    fn prompt_save_path(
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
    fn load_into_session(&mut self, id: usize, cx: &mut Context<Self>) {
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

    fn open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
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

    fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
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

    fn save_file(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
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
    fn write_doc(&mut self, id: usize, path: &Path, cx: &mut Context<Self>) -> bool {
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

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.add_script(None, "untitled", "", window, cx);
        self.status = "New file".into();
    }

    fn new_notebook(&mut self, _: &NewNotebook, window: &mut Window, cx: &mut Context<Self>) {
        self.add_notebook(None, "untitled.bln", crate::notebook::STARTER, window, cx);
        self.status = "New notebook".into();
    }

    fn format_document(&mut self, _: &FormatDocument, window: &mut Window, cx: &mut Context<Self>) {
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

    fn copy_console(&mut self, _: &CopyConsole, _: &mut Window, cx: &mut Context<Self>) {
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

    fn clear_console(&mut self, _: &ClearConsole, _: &mut Window, cx: &mut Context<Self>) {
        self.console_dropped += self.console.len() as u64;
        self.console.clear();
        self.console_partial.clear();
        cx.notify();
    }

    fn set_theme(mode: Option<ThemeMode>, window: &mut Window, cx: &mut Context<Self>) {
        match mode {
            Some(mode) => Theme::change(mode, Some(window), cx),
            None => Theme::sync_system_appearance(Some(window), cx),
        }
        crate::settings::save_theme(mode);
        cx.refresh_windows();
    }

    // ---- results ---------------------------------------------------------

    fn table_pane(view: Arc<TableView>, window: &mut Window, cx: &mut Context<Self>) -> TablePane {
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
    fn open_table_in_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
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
    fn export_table_grid(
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
    fn load_table_page(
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
    fn view_variable(&mut self, name: &str, cx: &mut Context<Self>) {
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

    fn clear_results(&mut self, _: &ClearResults, _: &mut Window, cx: &mut Context<Self>) {
        self.results.clear();
        self.pending.clear();
        self.selected_result = 0;
        cx.notify();
    }

    /// Show a plot at the size of the centre area, in a tab of its own.
    fn open_plot_in_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Shown::Plot { image, .. }) = self.results.get(index) else {
            return;
        };
        let image = image.clone();
        self.push_doc(None, &format!("Plot {}", index + 1), DocKind::Image(image));
        cx.notify();
    }

    /// Copy a plot to the system clipboard as a PNG image (at the chosen
    /// export scale) or as raw SVG markup.
    fn copy_plot(&mut self, index: usize, kind: PlotFile, cx: &mut Context<Self>) {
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

    fn cycle_png_preset(&mut self, cx: &mut Context<Self>) {
        self.png_preset = self.png_preset.next();
        self.status = format!("PNG export scale: {}", self.png_preset.label()).into();
        cx.notify();
    }

    /// Ask where to save a plot, then write it there.
    fn save_plot(&mut self, index: usize, kind: PlotFile, cx: &mut Context<Self>) {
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

    fn adopt_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible_tabs: &[SidebarTab] = if self.layout.shows_extra_tools() {
            &SidebarTab::ALL
        } else {
            &[SidebarTab::Files, SidebarTab::Examples, SidebarTab::Help]
        };
        let active_tab = if visible_tabs.contains(&self.sidebar) {
            self.sidebar
        } else {
            SidebarTab::Files
        };
        let body = match active_tab {
            SidebarTab::Files => self.render_files(cx).into_any_element(),
            SidebarTab::Search => self.render_search(cx).into_any_element(),
            SidebarTab::Examples => self.render_examples(cx).into_any_element(),
            SidebarTab::Help => self.render_help(cx).into_any_element(),
            SidebarTab::Git => self.render_git(cx).into_any_element(),
        };
        let border = cx.theme().border;
        let pills: Vec<_> = visible_tabs
            .iter()
            .enumerate()
            .map(|(ix, &tab)| {
                let is_active = tab == active_tab;
                let tip = match tab {
                    SidebarTab::Files => "Workspace files and folders",
                    SidebarTab::Search => "Search text across workspace files",
                    SidebarTab::Examples => "Built-in BioLang example scripts and notebooks",
                    SidebarTab::Help => "Search BioLang builtin function reference",
                    SidebarTab::Git => "Git status, stage/unstage, diff preview, and commit",
                };
                let btn = Button::new(("sidebar-pill", ix))
                    .small()
                    .compact()
                    .label(tab.label())
                    .tooltip(tip);
                let btn = if is_active { btn.primary() } else { btn.ghost() };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.sidebar = tab;
                    if tab == SidebarTab::Git {
                        this.git_refresh(cx);
                    }
                    crate::settings::save_sidebar(tab.word());
                    cx.notify();
                }))
            })
            .collect();

        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .flex_wrap()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .border_b_1()
                    .border_color(border)
                    .children(pills),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let border = theme.border;
        let hover_bg = theme.list_hover;
        let mono = theme.mono_font_family.clone();

        let summary = if self.workspace.is_none() {
            "Open a folder to search files.".to_string()
        } else if self.search_results.files_searched == 0 {
            "Type a query and press Enter.".to_string()
        } else if self.search_results.truncated {
            format!(
                "{}+ matches (capped)",
                self.search_results.matches.len()
            )
        } else {
            format!(
                "{} matches in {} files",
                self.search_results.matches.len(),
                self.search_results.files_searched
            )
        };

        let hit_rows: Vec<_> = self
            .search_results
            .matches
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                let hit_clone = hit.clone();
                v_flex()
                    .id(("search-hit", index))
                    .px_2()
                    .py_1()
                    .gap_0p5()
                    .border_b_1()
                    .border_color(border.opacity(0.5))
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_search_match(&hit_clone, window, cx)
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .truncate()
                            .child(format!("{}:{}", hit.rel_path, hit.line)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(mono.clone())
                            .truncate()
                            .child(hit.preview.clone()),
                    )
            })
            .collect();

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(div().flex_1().min_w_0().child(Input::new(&self.search_input).small()))
                    .child(
                        Button::new("search-case")
                            .small()
                            .ghost()
                            .label(if self.search_case { "Aa✓" } else { "Aa" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_case = !this.search_case;
                                this.run_workspace_search(cx);
                            })),
                    )
                    .child(
                        Button::new("search-go")
                            .small()
                            .ghost()
                            .label("Find")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_workspace_search(cx)
                            })),
                    ),
            )
            .child(panel_heading(summary, cx))
            .child(
                div()
                    .id("search-results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(hit_rows),
            )
    }

    fn render_git(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let danger = theme.danger;
        let warning = theme.warning;
        let border = theme.border;
        let hover_bg = theme.list_hover;
        let active_bg = theme.list_active;
        let mono = theme.mono_font_family.clone();

        if !self.git_status.is_repo {
            return v_flex()
                .size_full()
                .child(panel_heading("Git", cx))
                .child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(muted)
                        .child("Open a Git-backed folder to inspect status, diffs, and commits."),
                )
                .into_any_element();
        }

        let branch = if self.git_status.branch.is_empty() {
            "detached".to_string()
        } else {
            self.git_status.branch.clone()
        };
        let count = self.git_status.entries.len();
        let workspace = self.workspace.clone();

        let entry_rows: Vec<_> = self
            .git_status
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let rel_path = entry.path.clone();
                let staged = entry.is_staged();
                let is_selected = self
                    .git_selected
                    .as_ref()
                    .is_some_and(|(p, s)| p == &rel_path && *s == staged);
                let badge = entry.badge();
                let badge_color = if entry.is_untracked() {
                    muted
                } else if staged {
                    primary
                } else {
                    warning
                };
                let open_path = workspace.as_ref().map(|root| root.join(&rel_path));
                let rel_for_select = rel_path.clone();
                let rel_for_stage = rel_path.clone();

                h_flex()
                    .id(("git-file", index))
                    .px_2()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .cursor_pointer()
                    .when(is_selected, |row| row.bg(active_bg))
                    .hover(move |row| row.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.git_select(rel_for_select.clone(), staged, cx)
                    }))
                    .child(
                        div()
                            .w(px(18.))
                            .flex_none()
                            .font_family(mono.clone())
                            .text_color(badge_color)
                            .child(badge),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .child(rel_path),
                    )
                    .when_some(open_path, |row, full_path| {
                        row.child(
                            Button::new(("git-open", index))
                                .small()
                                .ghost()
                                .label("↗")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_path(&full_path, false, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(("git-stage", index))
                            .small()
                            .ghost()
                            .label(if staged { "−" } else { "+" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.git_toggle_stage(&rel_for_stage, staged, cx);
                            })),
                    )
            })
            .collect();

        let diff_lines: Vec<_> = self
            .git_diff
            .lines()
            .map(|line| {
                let color = if line.starts_with('+') && !line.starts_with("+++") {
                    primary
                } else if line.starts_with('-') && !line.starts_with("---") {
                    danger
                } else if line.starts_with("@@") {
                    warning
                } else {
                    muted
                };
                div().text_color(color).child(line.to_string())
            })
            .collect();

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(format!("{branch} ({count})")),
                    )
                    .child(
                        Button::new("git-stage-all")
                            .small()
                            .ghost()
                            .label("+All")
                            .on_click(cx.listener(|this, _, _, cx| this.git_stage_all(cx))),
                    )
                    .child(
                        Button::new("git-refresh")
                            .small()
                            .ghost()
                            .label("↻")
                            .on_click(cx.listener(|this, _, _, cx| this.git_refresh(cx))),
                    ),
            )
            .child(
                div()
                    .id("git-files")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(entry_rows.is_empty(), |list| {
                        list.child(
                            div()
                                .p_3()
                                .text_xs()
                                .text_color(muted)
                                .child("Working tree clean."),
                        )
                    })
                    .children(entry_rows),
            )
            .when(!diff_lines.is_empty(), |panel| {
                panel.child(
                    div()
                        .id("git-diff")
                        .h(px(180.))
                        .flex_none()
                        .overflow_y_scroll()
                        .border_t_1()
                        .border_color(border)
                        .px_2()
                        .py_1()
                        .font_family(mono.clone())
                        .text_xs()
                        .children(diff_lines),
                )
            })
            .child(
                v_flex()
                    .p_2()
                    .gap_1()
                    .border_t_1()
                    .border_color(border)
                    .child(Input::new(&self.git_commit_input).small())
                    .child(
                        Button::new("git-commit-btn")
                            .small()
                            .primary()
                            .label("Commit")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.git_commit(window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_files(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = match &self.workspace {
            Some(root) => file_name(root),
            None => "No folder open".to_string(),
        };
        let current = self.active_doc().and_then(|doc| doc.path.clone());

        v_flex()
            .size_full()
            .child(panel_heading(heading, cx))
            .child(
                div()
                    .id("files")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_sm()
                    .children(self.entries.iter().enumerate().map(|(index, entry)| {
                        let is_current = current.as_deref() == Some(entry.path.as_path());
                        let label = if entry.is_dir {
                            let marker = if self.expanded.contains(&entry.path) {
                                "▾"
                            } else {
                                "▸"
                            };
                            format!("{marker} {}", entry.name)
                        } else {
                            format!("   {}", entry.name)
                        };
                        let entry = entry.clone();
                        div()
                            .id(("file", index))
                            .pl(px(8. + 14. * entry.depth as f32))
                            .pr_2()
                            .py_0p5()
                            .truncate()
                            .cursor_pointer()
                            .when(is_current, |row| row.bg(cx.theme().list_active))
                            .hover(|row| row.bg(cx.theme().list_hover))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.click_entry(&entry, window, cx)
                            }))
                    })),
            )
    }

    fn render_examples(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let examples = crate::library::examples();
        let mut rows = Vec::new();
        let mut group = "";
        for (index, example) in examples.iter().enumerate() {
            if example.group != group {
                group = &example.group;
                rows.push(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_0p5()
                        .text_xs()
                        .text_color(muted)
                        .child(example.group.clone())
                        .into_any_element(),
                );
            }
            rows.push(
                div()
                    .id(("example", index))
                    .pl_5()
                    .pr_2()
                    .py_0p5()
                    .truncate()
                    .cursor_pointer()
                    .hover(|row| row.bg(cx.theme().list_hover))
                    .child(example.name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_example(index, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        div()
            .id("examples")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .children(rows)
    }

    fn render_help(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let query = self.help_search.read(cx).value().to_string();
        let matches = crate::library::search_builtins(&query);
        let selected = self
            .help_selected
            .as_deref()
            .and_then(|name| crate::library::builtins().iter().find(|b| b.name == name));

        v_flex()
            .size_full()
            .child(div().p_2().child(Input::new(&self.help_search).small()))
            .child(
                div()
                    .id("help-results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_sm()
                    .when(matches.is_empty(), |list| {
                        list.child(
                            div()
                                .p_3()
                                .text_color(muted)
                                .child("No builtin matches that."),
                        )
                    })
                    .children(matches.into_iter().enumerate().map(|(index, builtin)| {
                        let is_selected = selected.is_some_and(|s| s.name == builtin.name);
                        let name = builtin.name.clone();
                        h_flex()
                            .id(("builtin", index))
                            .px_3()
                            .py_0p5()
                            .gap_2()
                            .cursor_pointer()
                            .when(is_selected, |row| row.bg(cx.theme().list_active))
                            .hover(|row| row.bg(cx.theme().list_hover))
                            .child(div().font_family(mono.clone()).child(builtin.name.clone()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_right()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(builtin.category.clone()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.help_selected = Some(name.clone());
                                cx.notify();
                            }))
                    })),
            )
            .when_some(selected, |pane, builtin| {
                pane.child(
                    v_flex()
                        .p_3()
                        .gap_1()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .text_sm()
                        .child(
                            div()
                                .font_family(mono.clone())
                                .child(builtin.signature.clone()),
                        )
                        .child(div().text_color(muted).child(builtin.summary.clone()))
                        .when_some(builtin.example.clone(), |detail, example| {
                            detail.child(
                                div()
                                    .mt_1()
                                    .p_2()
                                    .rounded_md()
                                    .bg(cx.theme().muted)
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .child(example),
                            )
                        }),
                )
            })
    }

    fn render_documents(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_notebook(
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

    fn render_genome_browser(
        &self,
        doc_id: usize,
        genome: &GenomeState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use crate::genome::TrackContent;

        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let primary = theme.primary;
        let warning = theme.warning;
        let muted_bg = theme.muted;
        let title_bg = theme.title_bar;
        let mono = theme.mono_font_family.clone();

        let region = genome.region.clone();
        let pan_left = region.pan_left();
        let pan_right = region.pan_right();
        let zoom_in = region.zoom_in();
        let zoom_out = region.zoom_out();
        let reload_region = region.clone();
        let ticks = crate::genome::ruler_ticks(&region);

        let track_cards: Vec<_> = genome
            .tracks
            .iter()
            .enumerate()
            .map(|(track_index, track)| {
                let count_label = if track.truncated {
                    format!("{}+ items", group_thousands(track.feature_count))
                } else {
                    format!("{} items", group_thousands(track.feature_count))
                };

                let body = match &track.content {
                    TrackContent::Intervals { features, lanes } => {
                        let lane_h = 18.0f32;
                        let height = (*lanes as f32) * lane_h + 8.0;
                        let chrom = region.chrom.clone();
                        let track_name = track.name.clone();
                        let items: Vec<_> = features
                            .iter()
                            .enumerate()
                            .map(|(feat_ix, feat)| {
                                let (left, width) = region.project(feat.start, feat.end);
                                let top = feat.lane as f32 * lane_h + 4.0;
                                let color = if feat.reverse_strand { warning } else { primary };
                                let show_label = width >= 0.06 && !feat.label.is_empty();
                                let span_bp = feat.end.saturating_sub(feat.start) + 1;
                                let strand = if feat.reverse_strand { "-" } else { "+" };
                                let label = if feat.label.is_empty() {
                                    track_name.clone()
                                } else {
                                    feat.label.clone()
                                };
                                let pad = (span_bp / 2).max(100);
                                let inspected = InspectedFeature {
                                    title: format!("{label} ({})", track.format.label()),
                                    detail: format!(
                                        "{chrom}:{}-{} · {} bp · strand {strand}",
                                        group_thousands(feat.start as usize),
                                        group_thousands(feat.end as usize),
                                        group_thousands(span_bp as usize),
                                    ),
                                    region: crate::genome::Region::new(
                                        chrom.clone(),
                                        feat.start.saturating_sub(pad).max(1),
                                        feat.end.saturating_add(pad),
                                    ),
                                };
                                div()
                                    .id((
                                        "gfeat",
                                        doc_id * 1_000_000 + track_index * 10_000 + feat_ix,
                                    ))
                                    .absolute()
                                    .left(gpui_kit::relative(left))
                                    .w(gpui_kit::relative(width))
                                    .top(px(top))
                                    .h(px(14.))
                                    .rounded_sm()
                                    .bg(color.opacity(0.85))
                                    .cursor_pointer()
                                    .hover(move |el| el.bg(color))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(idx) = this.doc_index(doc_id) {
                                            if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                                                g.selected = Some(inspected.clone());
                                                cx.notify();
                                            }
                                        }
                                    }))
                                    .overflow_hidden()
                                    .px_1()
                                    .text_xs()
                                    .text_color(gpui_kit::white())
                                    .when(show_label, |el| el.child(feat.label.clone()))
                            })
                            .collect();
                        div()
                            .relative()
                            .w_full()
                            .h(px(height))
                            .bg(muted_bg.opacity(0.2))
                            .overflow_hidden()
                            .children(items)
                            .into_any_element()
                    }
                    TrackContent::Variants { variants } => {
                        let chrom = region.chrom.clone();
                        let markers: Vec<_> = variants
                            .iter()
                            .enumerate()
                            .map(|(var_ix, v)| {
                                let (left, _) = region.project(v.pos, v.pos);
                                let color = if v.passed { primary } else { warning };
                                let inspected = InspectedFeature {
                                    title: format!("Variant {}>{}", v.ref_allele, v.alt_allele),
                                    detail: format!(
                                        "{chrom}:{} · QUAL {} · {}",
                                        group_thousands(v.pos as usize),
                                        if v.qual.is_empty() { "." } else { &v.qual },
                                        if v.passed { "PASS" } else { "filtered" }
                                    ),
                                    region: crate::genome::Region::new(
                                        chrom.clone(),
                                        v.pos.saturating_sub(250).max(1),
                                        v.pos.saturating_add(250),
                                    ),
                                };
                                div()
                                    .id((
                                        "gvar",
                                        doc_id * 1_000_000 + track_index * 10_000 + var_ix,
                                    ))
                                    .absolute()
                                    .left(gpui_kit::relative(left))
                                    .top(px(4.))
                                    .bottom(px(4.))
                                    .w(px(5.))
                                    .rounded_sm()
                                    .bg(color)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(idx) = this.doc_index(doc_id) {
                                            if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                                                g.selected = Some(inspected.clone());
                                                cx.notify();
                                            }
                                        }
                                    }))
                            })
                            .collect();
                        let summary_pills: Vec<_> = variants
                            .iter()
                            .take(6)
                            .enumerate()
                            .map(|(pill_ix, v)| {
                                let color = if v.passed { muted } else { warning };
                                let inspected = InspectedFeature {
                                    title: format!("Variant {}>{}", v.ref_allele, v.alt_allele),
                                    detail: format!(
                                        "{chrom}:{} · QUAL {} · {}",
                                        group_thousands(v.pos as usize),
                                        if v.qual.is_empty() { "." } else { &v.qual },
                                        if v.passed { "PASS" } else { "filtered" }
                                    ),
                                    region: crate::genome::Region::new(
                                        chrom.clone(),
                                        v.pos.saturating_sub(250).max(1),
                                        v.pos.saturating_add(250),
                                    ),
                                };
                                div()
                                    .id((
                                        "gvar-pill",
                                        doc_id * 1_000_000 + track_index * 10_000 + pill_ix,
                                    ))
                                    .px_1()
                                    .rounded_sm()
                                    .bg(muted_bg)
                                    .cursor_pointer()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(color)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(idx) = this.doc_index(doc_id) {
                                            if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                                                g.selected = Some(inspected.clone());
                                                cx.notify();
                                            }
                                        }
                                    }))
                                    .child(format!(
                                        "{} {}>{}",
                                        group_thousands(v.pos as usize),
                                        v.ref_allele,
                                        v.alt_allele
                                    ))
                            })
                            .collect();
                        v_flex()
                            .w_full()
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(32.))
                                    .bg(muted_bg.opacity(0.2))
                                    .overflow_hidden()
                                    .children(markers),
                            )
                            .when(!summary_pills.is_empty(), |col| {
                                col.child(
                                    h_flex()
                                        .px_2()
                                        .py_1()
                                        .gap_1()
                                        .flex_wrap()
                                        .border_t_1()
                                        .border_color(border.opacity(0.5))
                                        .children(summary_pills),
                                )
                            })
                            .into_any_element()
                    }
                    TrackContent::Alignments {
                        reads,
                        lanes,
                        coverage,
                        max_depth,
                    } => {
                        let peak = (*max_depth).max(1) as f32;
                        let cov_bars: Vec<_> = coverage
                            .iter()
                            .map(|&depth| {
                                if depth == 0 {
                                    div().flex_1().h(px(1.)).bg(border.opacity(0.35))
                                } else {
                                    let frac = (depth as f32 / peak).clamp(0.06, 1.0);
                                    div()
                                        .flex_1()
                                        .h(gpui_kit::relative(frac))
                                        .bg(primary.opacity(0.75))
                                }
                            })
                            .collect();
                        let lane_h = 10.0f32;
                        let pileup_h = (*lanes as f32) * lane_h + 6.0;
                        let chrom = region.chrom.clone();
                        let read_els: Vec<_> = reads
                            .iter()
                            .enumerate()
                            .map(|(read_ix, read)| {
                                let (left, width) = region.project(read.start, read.end);
                                let top = read.lane as f32 * lane_h + 3.0;
                                let color = if read.reverse_strand { warning } else { primary };
                                let span_bp = read.end.saturating_sub(read.start) + 1;
                                let strand = if read.reverse_strand { "reverse" } else { "forward" };
                                let inspected = InspectedFeature {
                                    title: format!("Read {}", read.qname),
                                    detail: format!(
                                        "{chrom}:{}-{} · {} bp · MAPQ {} · {strand}",
                                        group_thousands(read.start as usize),
                                        group_thousands(read.end as usize),
                                        group_thousands(span_bp as usize),
                                        read.mapq,
                                    ),
                                    region: crate::genome::Region::new(
                                        chrom.clone(),
                                        read.start.saturating_sub(200).max(1),
                                        read.end.saturating_add(200),
                                    ),
                                };
                                div()
                                    .id((
                                        "gread",
                                        doc_id * 1_000_000 + track_index * 10_000 + read_ix,
                                    ))
                                    .absolute()
                                    .left(gpui_kit::relative(left))
                                    .w(gpui_kit::relative(width))
                                    .top(px(top))
                                    .h(px(7.))
                                    .rounded_sm()
                                    .bg(color.opacity(0.8))
                                    .cursor_pointer()
                                    .hover(move |el| el.bg(color))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(idx) = this.doc_index(doc_id) {
                                            if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                                                g.selected = Some(inspected.clone());
                                                cx.notify();
                                            }
                                        }
                                    }))
                            })
                            .collect();
                        v_flex()
                            .w_full()
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(40.))
                                    .bg(muted_bg.opacity(0.2))
                                    .child(
                                        h_flex()
                                            .size_full()
                                            .items_end()
                                            .gap(px(1.))
                                            .children(cov_bars),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(2.))
                                            .left(px(6.))
                                            .text_xs()
                                            .font_family(mono.clone())
                                            .text_color(muted)
                                            .child(format!("max depth: {}", max_depth)),
                                    ),
                            )
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(pileup_h))
                                    .border_t_1()
                                    .border_color(border.opacity(0.5))
                                    .overflow_hidden()
                                    .children(read_els),
                            )
                            .into_any_element()
                    }
                    TrackContent::Signal { bins, max_value } => {
                        let peak = if *max_value > 0.0 { *max_value } else { 1.0 };
                        let bars: Vec<_> = bins
                            .iter()
                            .map(|&val| {
                                if val <= 0.0 {
                                    div().flex_1().h(px(1.)).bg(border.opacity(0.35))
                                } else {
                                    let frac = (val / peak).clamp(0.05, 1.0) as f32;
                                    div()
                                        .flex_1()
                                        .h(gpui_kit::relative(frac))
                                        .bg(primary)
                                }
                            })
                            .collect();
                        div()
                            .relative()
                            .w_full()
                            .h(px(56.))
                            .bg(muted_bg.opacity(0.2))
                            .child(
                                h_flex()
                                    .size_full()
                                    .items_end()
                                    .gap(px(1.))
                                    .children(bars),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(2.))
                                    .left(px(6.))
                                    .text_xs()
                                    .font_family(mono.clone())
                                    .text_color(muted)
                                    .child(format!(
                                        "0 – {}",
                                        crate::table_stats::format_stat(*max_value)
                                    )),
                            )
                            .into_any_element()
                    }
                };

                v_flex()
                    .id(("gtrack", doc_id * 1_000 + track_index))
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .items_center()
                            .bg(title_bg)
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .child(track.name.clone()),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(muted_bg)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(track.format.label()),
                            )
                            .when(track.indexed, |bar| {
                                bar.child(
                                    div()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(primary.opacity(0.18))
                                        .text_xs()
                                        .text_color(primary)
                                        .child("indexed"),
                                )
                            })
                            .child(div().text_xs().text_color(muted).child(count_label))
                            .when_some(track.note.clone(), |bar, note| {
                                bar.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(warning)
                                        .child(note),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                Button::new(("gtrack-del", doc_id * 1_000 + track_index))
                                    .small()
                                    .ghost()
                                    .label("×")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.genome_remove_track(doc_id, track_index, cx)
                                    })),
                            ),
                    )
                    .child(body)
            })
            .collect();

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(div().w(px(230.)).child(Input::new(&genome.region_input).small()))
                    .child(
                        Button::new(("gb-go", doc_id))
                            .small()
                            .ghost()
                            .label("Go")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_go_from_input(doc_id, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("gb-left", doc_id))
                            .small()
                            .ghost()
                            .label("◀")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_go(doc_id, pan_left.clone(), window, cx)
                            })),
                    )
                    .child(
                        Button::new(("gb-right", doc_id))
                            .small()
                            .ghost()
                            .label("▶")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_go(doc_id, pan_right.clone(), window, cx)
                            })),
                    )
                    .child(
                        Button::new(("gb-zoom-in", doc_id))
                            .small()
                            .ghost()
                            .label("+")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_go(doc_id, zoom_in.clone(), window, cx)
                            })),
                    )
                    .child(
                        Button::new(("gb-zoom-out", doc_id))
                            .small()
                            .ghost()
                            .label("−")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_go(doc_id, zoom_out.clone(), window, cx)
                            })),
                    )
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(region.span_label()),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new(("gb-reload", doc_id))
                            .small()
                            .ghost()
                            .label("Reload")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_go(doc_id, reload_region.clone(), window, cx)
                            })),
                    )
                    .child(
                        Button::new(("gb-add", doc_id))
                            .small()
                            .primary()
                            .label("+ Add Track…")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.genome_add_track_prompt(doc_id, window, cx)
                            })),
                    ),
            )
            .child(
                h_flex()
                    .px_4()
                    .py_1()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(title_bg)
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(muted)
                    .children(ticks.into_iter().enumerate().map(|(i, label)| {
                        if i == 0 {
                            div().child(format!("{} : {label}", region.chrom))
                        } else {
                            div().child(label)
                        }
                    })),
            )
            .child(
                div()
                    .id(("gb-tracks-scroll", doc_id))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .when(track_cards.is_empty(), |col| {
                                col.child(
                                    div()
                                        .p_4()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(border)
                                        .text_sm()
                                        .text_color(muted)
                                        .child("No tracks loaded. Click \"+ Add Track…\" or open any BED, GFF, VCF, SAM, BAM, or bigWig file and click \"Genome Track\"."),
                                )
                            })
                            .children(track_cards),
                    ),
            )
            .when_some(genome.selected.clone(), |panel, info| {
                let target_region = info.region.clone();
                panel.child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .border_t_1()
                        .border_color(border)
                        .bg(title_bg)
                        .text_xs()
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(info.title),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .text_color(muted)
                                .child(info.detail),
                        )
                        .child(
                            Button::new(("gb-zoom-feat", doc_id))
                                .small()
                                .ghost()
                                .label("Zoom to Feature")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.genome_go(doc_id, target_region.clone(), window, cx)
                                })),
                        )
                        .child(
                            Button::new(("gb-clear-sel", doc_id))
                                .small()
                                .ghost()
                                .label("×")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(idx) = this.doc_index(doc_id) {
                                        if let DocKind::Genome(g) = &mut this.docs[idx].kind {
                                            g.selected = None;
                                            cx.notify();
                                        }
                                    }
                                })),
                        ),
                )
            })
    }

    fn render_api_client(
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

    fn render_bottom_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_terminal(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_console(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_run_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_variables(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_pipe_xray(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn render_column_stats(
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

    fn render_palette(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

/// Completions, hover documentation, and go-to-definition for BioLang editors.
struct Completions {
    variables: std::rc::Rc<std::cell::RefCell<Vec<Variable>>>,
    workspace: std::rc::Rc<std::cell::RefCell<Option<PathBuf>>>,
    current_path: Option<PathBuf>,
}

impl CompletionProvider for Completions {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: lsp_types::CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<gpui_kit::Result<lsp_types::CompletionResponse>> {
        let source = text.to_string();
        let found = crate::complete::candidates_with_vars(&source, offset, &self.variables.borrow());
        // Each item says what it replaces, so choosing one swaps the whole
        // word even when the menu opened part-way through typing it.
        let start = crate::complete::prefix_start(&source, offset);
        let range = lsp_types::Range::new(position_of(&source, start), position_of(&source, offset));
        let items = found
            .into_iter()
            .enumerate()
            .map(|(index, candidate)| lsp_types::CompletionItem {
                kind: Some(match candidate.kind {
                    crate::complete::Kind::Variable | crate::complete::Kind::Name => {
                        lsp_types::CompletionItemKind::VARIABLE
                    }
                    crate::complete::Kind::Field => lsp_types::CompletionItemKind::FIELD,
                    crate::complete::Kind::Function => lsp_types::CompletionItemKind::FUNCTION,
                    crate::complete::Kind::Keyword => lsp_types::CompletionItemKind::KEYWORD,
                }),
                detail: Some(candidate.detail),
                documentation: candidate.documentation.map(lsp_types::Documentation::String),
                // Keep the order given: nearest names first.
                sort_text: Some(format!("{index:04}")),
                text_edit: Some(lsp_types::CompletionTextEdit::Edit(lsp_types::TextEdit {
                    range,
                    new_text: candidate.label.clone(),
                })),
                label: candidate.label,
                ..Default::default()
            })
            .collect();
        Task::ready(Ok(lsp_types::CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        !new_text.is_empty()
            && new_text
                .chars()
                .all(|character| character.is_alphanumeric() || character == '_' || character == '.')
    }
}

impl HoverProvider for Completions {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Task<gpui_kit::Result<Option<lsp_types::Hover>>> {
        let source = text.to_string();
        let hover = crate::editor_lsp::hover_markdown(&source, offset, &self.variables.borrow())
            .map(|(markdown, range)| lsp_types::Hover {
                contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                    kind: lsp_types::MarkupKind::Markdown,
                    value: markdown,
                }),
                range: Some(lsp_types::Range::new(
                    position_of(&source, range.start),
                    position_of(&source, range.end),
                )),
            });
        Task::ready(Ok(hover))
    }
}

impl DefinitionProvider for Completions {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Task<gpui_kit::Result<Vec<lsp_types::LocationLink>>> {
        let source = text.to_string();
        let mut links = Vec::new();
        if let Some((origin, full, name)) = crate::editor_lsp::find_definition(&source, offset) {
            if let Ok(uri) = "file:///current.bl".parse::<lsp_types::Uri>() {
                links.push(lsp_types::LocationLink {
                    origin_selection_range: Some(lsp_types::Range::new(
                        position_of(&source, origin.start),
                        position_of(&source, origin.end),
                    )),
                    target_uri: uri,
                    target_range: lsp_types::Range::new(
                        position_of(&source, full.start),
                        position_of(&source, full.end),
                    ),
                    target_selection_range: lsp_types::Range::new(
                        position_of(&source, name.start),
                        position_of(&source, name.end),
                    ),
                });
            }
        } else if let Some((word, origin)) = crate::editor_lsp::word_at(&source, offset) {
            if let Some(root) = self.workspace.borrow().clone() {
                if let Some(found) = crate::editor_lsp::find_workspace_definition(
                    &root,
                    self.current_path.as_deref(),
                    &source,
                    word,
                ) {
                    if let (Ok(target_text), Some(uri)) = (
                        std::fs::read_to_string(&found.path),
                        path_to_file_uri(&found.path),
                    ) {
                        links.push(lsp_types::LocationLink {
                            origin_selection_range: Some(lsp_types::Range::new(
                                position_of(&source, origin.start),
                                position_of(&source, origin.end),
                            )),
                            target_uri: uri,
                            target_range: lsp_types::Range::new(
                                position_of(&target_text, found.full_range.start),
                                position_of(&target_text, found.full_range.end),
                            ),
                            target_selection_range: lsp_types::Range::new(
                                position_of(&target_text, found.name_range.start),
                                position_of(&target_text, found.name_range.end),
                            ),
                        });
                    }
                }
            }
        }
        Task::ready(Ok(links))
    }
}

fn path_to_file_uri(path: &Path) -> Option<lsp_types::Uri> {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    encoded.push_str("file:///");
    for b in raw.trim_start_matches('/').bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                encoded.push(b as char);
            }
            _ => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    encoded.parse().ok()
}

fn uri_to_path(uri: &lsp_types::Uri) -> Option<PathBuf> {
    let s = uri.as_str();
    let rest = s.strip_prefix("file:///")?;
    if rest == "current.bl" {
        return None;
    }
    let mut decoded = Vec::with_capacity(rest.len());
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    decoded.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let path_str = String::from_utf8(decoded).ok()?;
    #[cfg(target_os = "windows")]
    {
        Some(PathBuf::from(path_str.replace('/', "\\")))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Some(PathBuf::from(format!("/{path_str}")))
    }
}

/// The virtualised grid over one displayed table.
pub struct Grid {
    view: Arc<TableView>,
    columns: Vec<Column>,
    filter: String,
    sort: Option<(usize, Direction)>,
    /// The rows on screen, as indices into `view.rows`.
    order: Vec<usize>,
    /// Whether the Column Statistics drawer is open for this grid.
    show_stats: bool,
    /// Cached summary statistics over `order` when `show_stats` is true.
    stats: Vec<crate::table_stats::ColumnSummary>,
    /// Selected numeric columns for instant 2D Scatter / Volcano quick-plots.
    scatter_x: Option<usize>,
    scatter_y: Option<usize>,
}

impl Grid {
    fn new(view: Arc<TableView>) -> Self {
        let (scatter_x, scatter_y) = default_scatter_columns(&view);
        let columns = view
            .columns
            .iter()
            .zip(&view.types)
            .enumerate()
            .map(|(index, (name, kind))| {
                // Wide enough for the header and the first screens of values,
                // within limits: a sequence column should not push the rest
                // out of sight, and every column stays resizable.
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
                let column =
                    Column::new(format!("c{index}"), format!("{name}  {kind}"))
                        .width(px(width))
                        .sortable();
                // Numbers line up on the right, as in every other data tool.
                if matches!(*kind, "int" | "dbl") {
                    column.text_right()
                } else {
                    column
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
            scatter_x,
            scatter_y,
        }
    }

    fn numeric_columns(&self) -> Vec<usize> {
        self.view
            .types
            .iter()
            .enumerate()
            .filter_map(|(i, t)| matches!(*t, "int" | "dbl").then_some(i))
            .collect()
    }

    fn cycle_scatter_x(&mut self) {
        let nums = self.numeric_columns();
        if nums.is_empty() {
            return;
        }
        let pos = self
            .scatter_x
            .and_then(|cur| nums.iter().position(|&i| i == cur))
            .map(|p| (p + 1) % nums.len())
            .unwrap_or(0);
        self.scatter_x = Some(nums[pos]);
    }

    fn cycle_scatter_y(&mut self) {
        let nums = self.numeric_columns();
        if nums.is_empty() {
            return;
        }
        let pos = self
            .scatter_y
            .and_then(|cur| nums.iter().position(|&i| i == cur))
            .map(|p| (p + 1) % nums.len())
            .unwrap_or(0);
        self.scatter_y = Some(nums[pos]);
    }

    fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        self.rearrange();
        if self.show_stats {
            self.stats = crate::table_stats::summarize(&self.view, &self.order);
        }
    }

    fn toggle_stats(&mut self) {
        self.show_stats = !self.show_stats;
        if self.show_stats {
            self.stats = crate::table_stats::summarize(&self.view, &self.order);
        }
    }

    fn rearrange(&mut self) {
        self.order = crate::table::arrange(&self.view, &self.filter, self.sort);
    }

    /// Rows on screen after filtering.
    fn shown(&self) -> usize {
        self.order.len()
    }
}

fn default_scatter_columns(view: &TableView) -> (Option<usize>, Option<usize>) {
    let nums: Vec<usize> = view
        .types
        .iter()
        .enumerate()
        .filter_map(|(i, t)| matches!(*t, "int" | "dbl").then_some(i))
        .collect();
    if nums.len() < 2 {
        return (None, None);
    }
    let find_matching = |patterns: &[&str]| -> Option<usize> {
        nums.iter().copied().find(|&i| {
            let lower = view.columns[i].to_ascii_lowercase();
            patterns.iter().any(|pat| lower.contains(pat))
        })
    };
    let fc = find_matching(&["log2fc", "log2fold", "logfc", "lfc", "fold"]);
    let pval = find_matching(&["padj", "fdr", "qval", "pval", "p_val"]);
    match (fc, pval) {
        (Some(x), Some(y)) if x != y => (Some(x), Some(y)),
        _ => (Some(nums[0]), Some(nums[1])),
    }
}

fn format_filter_clause(column: &str, value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        let escaped = value.replace('"', "");
        format!("{column}=\"{escaped}\"")
    } else {
        format!("{column}={value}")
    }
}

/// Lightweight native Markdown preview for notebook prose cells (headings,
/// blockquotes, bullet lists, non-BioLang fenced blocks, and paragraphs).
fn render_markdown_preview(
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

impl TableDelegate for Grid {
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
        self.rearrange();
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
        // A ragged row is a runtime bug, but it should cost a blank cell, not
        // the window.
        self.order
            .get(row_ix)
            .and_then(|&row| self.view.rows.get(row))
            .and_then(|row| row.get(col_ix))
            .cloned()
            .unwrap_or_default()
    }
}
