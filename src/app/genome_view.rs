use super::*;

impl Studio {
    // ---- genome browser --------------------------------------------------

    pub(super) fn open_genome_browser(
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

    pub(super) fn open_in_genome_browser(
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

    pub(super) fn create_genome_tab(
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

    pub(super) fn genome_add_track_prompt(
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

    pub(super) fn genome_add_track(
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

    pub(super) fn genome_remove_track(&mut self, doc_id: usize, track_index: usize, cx: &mut Context<Self>) {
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

    pub(super) fn genome_go_from_input(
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

    pub(super) fn genome_go(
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

    pub(super) fn render_genome_browser(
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

}
