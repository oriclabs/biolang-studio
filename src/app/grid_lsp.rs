use super::*;

/// Completions, hover documentation, and go-to-definition for BioLang editors.
pub(super) struct Completions {
    pub(super) variables: std::rc::Rc<std::cell::RefCell<Vec<Variable>>>,
    pub(super) workspace: std::rc::Rc<std::cell::RefCell<Option<PathBuf>>>,
    pub(super) current_path: Option<PathBuf>,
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

pub(super) fn uri_to_path(uri: &lsp_types::Uri) -> Option<PathBuf> {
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
    pub(super) view: Arc<TableView>,
    pub(super) columns: Vec<Column>,
    pub(super) filter: String,
    pub(super) sort: Option<(usize, Direction)>,
    /// The rows on screen, as indices into `view.rows`.
    pub(super) order: Vec<usize>,
    /// Whether the Column Statistics drawer is open for this grid.
    pub(super) show_stats: bool,
    /// Cached summary statistics over `order` when `show_stats` is true.
    pub(super) stats: Vec<crate::table_stats::ColumnSummary>,
    /// Selected numeric columns for instant 2D Scatter / Volcano quick-plots.
    pub(super) scatter_x: Option<usize>,
    pub(super) scatter_y: Option<usize>,
}

impl Grid {
    pub(super) fn new(view: Arc<TableView>) -> Self {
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

    pub(super) fn numeric_columns(&self) -> Vec<usize> {
        self.view
            .types
            .iter()
            .enumerate()
            .filter_map(|(i, t)| matches!(*t, "int" | "dbl").then_some(i))
            .collect()
    }

    pub(super) fn cycle_scatter_x(&mut self) {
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

    pub(super) fn cycle_scatter_y(&mut self) {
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

    pub(super) fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        self.rearrange();
        if self.show_stats {
            self.stats = crate::table_stats::summarize(&self.view, &self.order);
        }
    }

    pub(super) fn toggle_stats(&mut self) {
        self.show_stats = !self.show_stats;
        if self.show_stats {
            self.stats = crate::table_stats::summarize(&self.view, &self.order);
        }
    }

    pub(super) fn rearrange(&mut self) {
        self.order = crate::table::arrange(&self.view, &self.filter, self.sort);
    }

    /// Rows on screen after filtering.
    pub(super) fn shown(&self) -> usize {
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

pub(super) fn format_filter_clause(column: &str, value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        let escaped = value.replace('"', "");
        format!("{column}=\"{escaped}\"")
    } else {
        format!("{column}={value}")
    }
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
