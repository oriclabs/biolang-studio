use super::*;

impl Studio {
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_git(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_files(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_examples(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_help(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

}
