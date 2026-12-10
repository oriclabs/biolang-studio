//! Summary statistics and sparkline histograms for a [`TableView`].
//!
//! Computed over the currently visible (filtered) row indices so the Column
//! Statistics drawer updates live as the user filters a table.

use std::collections::HashMap;

use crate::table::{is_missing, TableView};

/// Number of histogram bins for numeric columns.
const HISTOGRAM_BINS: usize = 12;
/// Top frequent categories shown for non-numeric columns.
const TOP_CATEGORIES: usize = 4;

#[derive(Debug, Clone)]
pub struct ColumnSummary {
    pub name: String,
    pub kind: &'static str,
    pub total: usize,
    pub non_missing: usize,
    pub missing: usize,
    pub unique: usize,
    pub detail: ColumnDetail,
}

#[derive(Debug, Clone)]
pub enum ColumnDetail {
    Numeric(NumericStats),
    Categorical(Vec<CategoryCount>),
    Empty,
}

#[derive(Debug, Clone)]
pub struct NumericStats {
    pub min: f64,
    pub q25: f64,
    pub median: f64,
    pub mean: f64,
    pub sd: f64,
    pub q75: f64,
    pub max: f64,
    /// Normalized bin heights in `0.0..=1.0` for sparkline rendering.
    pub bins: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CategoryCount {
    pub value: String,
    pub count: usize,
    /// Count divided by non-missing count in `0.0..=1.0`.
    pub share: f32,
}

impl ColumnSummary {
    pub fn missing_pct(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            (self.missing as f64 / self.total as f64) * 100.0
        }
    }
}

/// Compute summary statistics for every column of `view` over `row_indices`.
pub fn summarize(view: &TableView, row_indices: &[usize]) -> Vec<ColumnSummary> {
    let total = row_indices.len();
    view.columns
        .iter()
        .enumerate()
        .map(|(col_ix, name)| {
            let kind = view.types.get(col_ix).copied().unwrap_or("str");
            summarize_column(view, row_indices, col_ix, name, kind, total)
        })
        .collect()
}

fn summarize_column(
    view: &TableView,
    row_indices: &[usize],
    col_ix: usize,
    name: &str,
    kind: &'static str,
    total: usize,
) -> ColumnSummary {
    let is_numeric = matches!(kind, "int" | "dbl");
    let mut missing = 0usize;

    if is_numeric {
        let mut values: Vec<f64> = Vec::new();
        let mut unique_bits: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for &row_ix in row_indices {
            let cell = view
                .rows
                .get(row_ix)
                .and_then(|row| row.get(col_ix))
                .map(String::as_str)
                .unwrap_or("");
            if is_missing(cell) {
                missing += 1;
                continue;
            }
            match cell.parse::<f64>() {
                Ok(v) if v.is_finite() => {
                    // Canonicalize -0.0 to 0.0 for distinct counting.
                    let key = if v == 0.0 { 0.0_f64.to_bits() } else { v.to_bits() };
                    unique_bits.insert(key);
                    values.push(v);
                }
                _ => missing += 1,
            }
        }
        let non_missing = values.len();
        let detail = if values.is_empty() {
            ColumnDetail::Empty
        } else {
            ColumnDetail::Numeric(compute_numeric(&mut values))
        };
        ColumnSummary {
            name: name.to_string(),
            kind,
            total,
            non_missing,
            missing,
            unique: unique_bits.len(),
            detail,
        }
    } else {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut non_missing = 0usize;
        for &row_ix in row_indices {
            let cell = view
                .rows
                .get(row_ix)
                .and_then(|row| row.get(col_ix))
                .map(String::as_str)
                .unwrap_or("");
            if is_missing(cell) {
                missing += 1;
            } else {
                non_missing += 1;
                *counts.entry(cell).or_insert(0) += 1;
            }
        }
        let unique = counts.len();
        let detail = if non_missing == 0 {
            ColumnDetail::Empty
        } else {
            let mut pairs: Vec<(&str, usize)> = counts.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            let top = pairs
                .into_iter()
                .take(TOP_CATEGORIES)
                .map(|(value, count)| CategoryCount {
                    value: value.to_string(),
                    count,
                    share: (count as f32 / non_missing as f32).clamp(0.0, 1.0),
                })
                .collect();
            ColumnDetail::Categorical(top)
        };
        ColumnSummary {
            name: name.to_string(),
            kind,
            total,
            non_missing,
            missing,
            unique,
            detail,
        }
    }
}

fn compute_numeric(values: &mut [f64]) -> NumericStats {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let min = values[0];
    let max = values[n - 1];
    let q25 = quantile(values, 0.25);
    let median = quantile(values, 0.50);
    let q75 = quantile(values, 0.75);

    let sum: f64 = values.iter().sum();
    let mean = sum / n as f64;
    let sd = if n > 1 {
        let variance = values
            .iter()
            .map(|&x| {
                let d = x - mean;
                d * d
            })
            .sum::<f64>()
            / (n - 1) as f64;
        variance.sqrt()
    } else {
        0.0
    };

    let bins = build_histogram(values, min, max);
    NumericStats {
        min,
        q25,
        median,
        mean,
        sd,
        q75,
        max,
        bins,
    }
}

/// Linear-interpolated quantile (R/NumPy type 7) over a sorted non-empty slice.
fn quantile(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    if n == 1 {
        return sorted[0];
    }
    let idx = p * (n - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    let frac = idx - lo as f64;
    sorted[lo] + frac * (sorted[hi] - sorted[lo])
}

fn build_histogram(sorted: &[f64], min: f64, max: f64) -> Vec<f32> {
    let mut counts = vec![0usize; HISTOGRAM_BINS];
    let span = max - min;
    if span <= 0.0 || !span.is_finite() {
        // Constant column: put all mass in the centre bin.
        counts[HISTOGRAM_BINS / 2] = sorted.len();
    } else {
        for &v in sorted {
            let scaled = ((v - min) / span) * HISTOGRAM_BINS as f64;
            let bin = (scaled.floor() as usize).min(HISTOGRAM_BINS - 1);
            counts[bin] += 1;
        }
    }
    let peak = counts.iter().copied().max().unwrap_or(1).max(1) as f32;
    counts.into_iter().map(|c| c as f32 / peak).collect()
}

/// Format a summary statistic cleanly for compact display (handles p-values in
/// scientific notation, integer-like floats without `.00`, and normal decimals).
pub fn format_stat(value: f64) -> String {
    if !value.is_finite() {
        return "NA".to_string();
    }
    let abs = value.abs();
    if abs == 0.0 {
        return "0".to_string();
    }
    if !(1e-3..1e6).contains(&abs) {
        return format!("{value:.2e}");
    }
    if (value - value.round()).abs() < 1e-9 && abs < 1e6 {
        return format!("{:.0}", value.round());
    }
    if abs >= 100.0 {
        format!("{value:.1}")
    } else if abs >= 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.3}")
    }
}

/// Generate a self-contained SVG quick-plot for column `col_ix` over the
/// currently visible `row_indices`:
/// - Numeric columns (`int`/`dbl`) render a 16-bin histogram with mean & median lines.
/// - Categorical columns render a horizontal bar chart of the top 12 values.
///
/// Returns `(title, svg_markup)`, or `None` when the column has no non-missing values.
pub fn quick_plot_svg(
    view: &TableView,
    row_indices: &[usize],
    col_ix: usize,
) -> Option<(String, String)> {
    let name = view.columns.get(col_ix)?;
    let kind = view.types.get(col_ix).copied().unwrap_or("str");
    if matches!(kind, "int" | "dbl") {
        let mut values: Vec<f64> = Vec::new();
        for &row_ix in row_indices {
            let cell = view
                .rows
                .get(row_ix)
                .and_then(|row| row.get(col_ix))
                .map(String::as_str)
                .unwrap_or("");
            if !is_missing(cell) {
                if let Ok(v) = cell.parse::<f64>() {
                    if v.is_finite() {
                        values.push(v);
                    }
                }
            }
        }
        if values.is_empty() {
            return None;
        }
        let svg = render_histogram_svg(name, &mut values, row_indices.len());
        Some((format!("{name} histogram"), svg))
    } else {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut non_missing = 0usize;
        for &row_ix in row_indices {
            let cell = view
                .rows
                .get(row_ix)
                .and_then(|row| row.get(col_ix))
                .map(String::as_str)
                .unwrap_or("");
            if !is_missing(cell) {
                non_missing += 1;
                *counts.entry(cell).or_insert(0) += 1;
            }
        }
        if non_missing == 0 {
            return None;
        }
        let mut pairs: Vec<(&str, usize)> = counts.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let total_unique = pairs.len();
        pairs.truncate(12);
        let svg = render_bar_svg(name, &pairs, non_missing, total_unique);
        Some((format!("{name} top values"), svg))
    }
}

fn render_histogram_svg(name: &str, values: &mut [f64], total_rows: usize) -> String {
    use std::fmt::Write as _;

    values.sort_by(f64::total_cmp);
    let n = values.len();
    let min = values[0];
    let max = values[n - 1];
    let median = quantile(values, 0.50);
    let mean = values.iter().sum::<f64>() / n as f64;

    const BINS: usize = 16;
    let mut counts = [0usize; BINS];
    let span = max - min;
    if span <= 0.0 || !span.is_finite() {
        counts[BINS / 2] = n;
    } else {
        for &v in values.iter() {
            let scaled = ((v - min) / span) * BINS as f64;
            let bin = (scaled.floor() as usize).min(BINS - 1);
            counts[bin] += 1;
        }
    }
    let peak = counts.iter().copied().max().unwrap_or(1).max(1) as f64;

    let w = 640.0_f64;
    let h = 380.0_f64;
    let ml = 62.0_f64;
    let mr = 24.0_f64;
    let mt = 56.0_f64;
    let mb = 56.0_f64;
    let pw = w - ml - mr;
    let ph = h - mt - mb;

    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"##
    );
    let _ = writeln!(out, r##"<rect width="{w}" height="{h}" fill="#ffffff"/>"##);
    let _ = writeln!(
        out,
        r##"<text x="{ml}" y="28" font-family="sans-serif" font-size="16" font-weight="600" fill="#18181b">Distribution of {}</text>"##,
        xml_escape(name)
    );
    let _ = writeln!(
        out,
        r##"<text x="{ml}" y="46" font-family="sans-serif" font-size="11" fill="#71717a">n = {n} (of {total_rows}) · mean {} · median {} · range {} to {}</text>"##,
        xml_escape(&format_stat(mean)),
        xml_escape(&format_stat(median)),
        xml_escape(&format_stat(min)),
        xml_escape(&format_stat(max)),
    );

    // Horizontal grid lines + Y labels
    for step in 0..=4 {
        let frac = step as f64 / 4.0;
        let y = mt + ph * (1.0 - frac);
        let tick_val = (peak * frac).round() as usize;
        let _ = writeln!(
            out,
            r##"<line x1="{ml}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="#e4e4e7" stroke-width="1"/>"##,
            ml + pw
        );
        let _ = writeln!(
            out,
            r##"<text x="{:.1}" y="{:.1}" text-anchor="end" font-family="sans-serif" font-size="10" fill="#71717a">{tick_val}</text>"##,
            ml - 8.0,
            y + 3.5
        );
    }

    // Bars
    let bin_w = pw / BINS as f64;
    for (i, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let bh = (count as f64 / peak) * ph;
        let x = ml + i as f64 * bin_w + 1.5;
        let y = mt + ph - bh;
        let bw = (bin_w - 3.0).max(2.0);
        let _ = writeln!(
            out,
            r##"<rect x="{x:.1}" y="{y:.1}" width="{bw:.1}" height="{bh:.1}" rx="2" fill="#2563eb" fill-opacity="0.82"/>"##
        );
    }

    // Mean & Median reference markers
    if span > 0.0 && span.is_finite() {
        let mean_x = ml + ((mean - min) / span).clamp(0.0, 1.0) * pw;
        let med_x = ml + ((median - min) / span).clamp(0.0, 1.0) * pw;
        let _ = writeln!(
            out,
            r##"<line x1="{mean_x:.1}" y1="{mt}" x2="{mean_x:.1}" y2="{:.1}" stroke="#dc2626" stroke-width="1.5" stroke-dasharray="4 3"/>"##,
            mt + ph
        );
        let _ = writeln!(
            out,
            r##"<line x1="{med_x:.1}" y1="{mt}" x2="{med_x:.1}" y2="{:.1}" stroke="#059669" stroke-width="1.5" stroke-dasharray="2 2"/>"##,
            mt + ph
        );
        let _ = writeln!(
            out,
            r##"<text x="{:.1}" y="46" text-anchor="end" font-family="sans-serif" font-size="10" fill="#dc2626">-- mean</text>"##,
            w - mr - 58.0
        );
        let _ = writeln!(
            out,
            r##"<text x="{:.1}" y="46" text-anchor="end" font-family="sans-serif" font-size="10" fill="#059669">.. median</text>"##,
            w - mr
        );
    }

    // Axes & X ticks
    let axis_y = mt + ph;
    let _ = writeln!(
        out,
        r##"<line x1="{ml}" y1="{axis_y:.1}" x2="{:.1}" y2="{axis_y:.1}" stroke="#52525b" stroke-width="1"/>"##,
        ml + pw
    );
    let _ = writeln!(
        out,
        r##"<line x1="{ml}" y1="{mt:.1}" x2="{ml}" y2="{axis_y:.1}" stroke="#52525b" stroke-width="1"/>"##
    );
    for step in 0..=4 {
        let frac = step as f64 / 4.0;
        let x = ml + pw * frac;
        let val = min + span * frac;
        let _ = writeln!(
            out,
            r##"<text x="{x:.1}" y="{:.1}" text-anchor="middle" font-family="sans-serif" font-size="10" fill="#52525b">{}</text>"##,
            axis_y + 16.0,
            xml_escape(&format_stat(val))
        );
    }
    let _ = writeln!(
        out,
        r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" font-family="sans-serif" font-size="11" fill="#3f3f46">{}</text>"##,
        ml + pw / 2.0,
        h - 14.0,
        xml_escape(name)
    );
    let _ = writeln!(out, "</svg>");
    out
}

fn render_bar_svg(
    name: &str,
    pairs: &[(&str, usize)],
    non_missing: usize,
    total_unique: usize,
) -> String {
    use std::fmt::Write as _;

    let w = 640.0_f64;
    let row_h = 26.0_f64;
    let mt = 56.0_f64;
    let mb = 28.0_f64;
    let h = (mt + mb + (pairs.len().max(1) as f64) * row_h).max(200.0);
    let ml = 160.0_f64;
    let mr = 86.0_f64;
    let pw = w - ml - mr;
    let peak = pairs.first().map(|p| p.1).unwrap_or(1).max(1) as f64;

    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h:.0}" viewBox="0 0 {w} {h:.0}">"##
    );
    let _ = writeln!(out, r##"<rect width="{w}" height="{h:.0}" fill="#ffffff"/>"##);
    let _ = writeln!(
        out,
        r##"<text x="20" y="28" font-family="sans-serif" font-size="16" font-weight="600" fill="#18181b">Top values of {}</text>"##,
        xml_escape(name)
    );
    let _ = writeln!(
        out,
        r##"<text x="20" y="45" font-family="sans-serif" font-size="11" fill="#71717a">showing {} of {} unique values · n = {non_missing}</text>"##,
        pairs.len(),
        total_unique
    );

    for (i, (label, count)) in pairs.iter().enumerate() {
        let y = mt + i as f64 * row_h;
        let bw = ((*count as f64 / peak) * pw).max(2.0);
        let pct = (*count as f64 / non_missing as f64) * 100.0;
        let short = if label.chars().count() > 22 {
            let mut s: String = label.chars().take(21).collect();
            s.push('…');
            s
        } else {
            (*label).to_string()
        };
        let _ = writeln!(
            out,
            r##"<text x="{:.1}" y="{:.1}" text-anchor="end" font-family="monospace" font-size="11" fill="#27272a">{}</text>"##,
            ml - 10.0,
            y + 15.0,
            xml_escape(&short)
        );
        let _ = writeln!(
            out,
            r##"<rect x="{ml:.1}" y="{:.1}" width="{bw:.1}" height="16" rx="3" fill="#2563eb" fill-opacity="0.82"/>"##,
            y + 3.0
        );
        let _ = writeln!(
            out,
            r##"<text x="{:.1}" y="{:.1}" font-family="sans-serif" font-size="10" fill="#52525b">{count} ({pct:.1}%)</text>"##,
            ml + bw + 8.0,
            y + 14.5
        );
    }

    let _ = writeln!(out, "</svg>");
    out
}

/// Generate a 2D scatter plot SVG for numeric columns `x_col` vs `y_col` over
/// the visible `row_indices`. When `neg_log10_y` is true, transforms positive Y
/// values as `-log10(y)` (ideal for instant Volcano plots of `log2FC` vs `padj`).
///
/// Returns `(title, svg_markup)`, or `None` when fewer than 2 valid `(x, y)` pairs exist.
pub fn scatter_plot_svg(
    view: &TableView,
    row_indices: &[usize],
    x_col: usize,
    y_col: usize,
    neg_log10_y: bool,
) -> Option<(String, String)> {
    use std::fmt::Write as _;

    let x_name = view.columns.get(x_col)?;
    let y_name = view.columns.get(y_col)?;
    let mut points: Vec<(f64, f64)> = Vec::new();
    for &row_ix in row_indices {
        let Some(row) = view.rows.get(row_ix) else {
            continue;
        };
        let xs = row.get(x_col).map(String::as_str).unwrap_or("");
        let ys = row.get(y_col).map(String::as_str).unwrap_or("");
        if is_missing(xs) || is_missing(ys) {
            continue;
        }
        let (Ok(xv), Ok(yv)) = (xs.parse::<f64>(), ys.parse::<f64>()) else {
            continue;
        };
        if !xv.is_finite() || !yv.is_finite() {
            continue;
        }
        let y_plot = if neg_log10_y {
            if yv <= 0.0 {
                300.0
            } else {
                -yv.log10()
            }
        } else {
            yv
        };
        if y_plot.is_finite() {
            points.push((xv, y_plot));
        }
    }
    if points.len() < 2 {
        return None;
    }

    let n = points.len();
    let (mut xmin, mut xmax) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut ymin, mut ymax) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut sx, mut sy) = (0.0, 0.0);
    for &(x, y) in &points {
        xmin = xmin.min(x);
        xmax = xmax.max(x);
        ymin = ymin.min(y);
        ymax = ymax.max(y);
        sx += x;
        sy += y;
    }
    let mx = sx / n as f64;
    let my = sy / n as f64;
    let (mut num, mut dx2, mut dy2) = (0.0, 0.0, 0.0);
    for &(x, y) in &points {
        let dx = x - mx;
        let dy = y - my;
        num += dx * dy;
        dx2 += dx * dx;
        dy2 += dy * dy;
    }
    let pearson_r = if dx2 > 0.0 && dy2 > 0.0 {
        Some(num / (dx2 * dy2).sqrt())
    } else {
        None
    };

    let x_pad = ((xmax - xmin) * 0.05).max(1e-9);
    let y_pad = ((ymax - ymin) * 0.05).max(1e-9);
    let x0 = xmin - x_pad;
    let x1 = xmax + x_pad;
    let y0 = if neg_log10_y { 0.0_f64.min(ymin) } else { ymin - y_pad };
    let y1 = ymax + y_pad;
    let x_span = (x1 - x0).max(1e-9);
    let y_span = (y1 - y0).max(1e-9);

    let w = 660.0_f64;
    let h = 420.0_f64;
    let ml = 68.0_f64;
    let mr = 24.0_f64;
    let mt = 56.0_f64;
    let mb = 56.0_f64;
    let pw = w - ml - mr;
    let ph = h - mt - mb;

    let y_label = if neg_log10_y {
        format!("-log10({y_name})")
    } else {
        y_name.clone()
    };
    let title = if neg_log10_y {
        format!("Volcano: {x_name} vs {y_label}")
    } else {
        format!("{x_name} vs {y_label}")
    };

    let mut out = String::with_capacity(8192);
    let _ = writeln!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"##
    );
    let _ = writeln!(out, r##"<rect width="{w}" height="{h}" fill="#ffffff"/>"##);
    let _ = writeln!(
        out,
        r##"<text x="{ml}" y="28" font-family="sans-serif" font-size="16" font-weight="600" fill="#18181b">{}</text>"##,
        xml_escape(&title)
    );
    let corr_text = match pearson_r {
        Some(r) => format!(" · Pearson r = {r:.3}"),
        None => String::new(),
    };
    let _ = writeln!(
        out,
        r##"<text x="{ml}" y="46" font-family="sans-serif" font-size="11" fill="#71717a">n = {n}{corr_text}</text>"##
    );

    // Grid & ticks
    for step in 0..=4 {
        let frac = step as f64 / 4.0;
        let y = mt + ph * (1.0 - frac);
        let yv = y0 + y_span * frac;
        let _ = writeln!(
            out,
            r##"<line x1="{ml}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="#e4e4e7" stroke-width="1"/>"##,
            ml + pw
        );
        let _ = writeln!(
            out,
            r##"<text x="{:.1}" y="{:.1}" text-anchor="end" font-family="sans-serif" font-size="10" fill="#71717a">{}</text>"##,
            ml - 8.0,
            y + 3.5,
            xml_escape(&format_stat(yv))
        );

        let x = ml + pw * frac;
        let xv = x0 + x_span * frac;
        let _ = writeln!(
            out,
            r##"<line x1="{x:.1}" y1="{mt}" x2="{x:.1}" y2="{:.1}" stroke="#f4f4f5" stroke-width="1"/>"##,
            mt + ph
        );
        let _ = writeln!(
            out,
            r##"<text x="{x:.1}" y="{:.1}" text-anchor="middle" font-family="sans-serif" font-size="10" fill="#52525b">{}</text>"##,
            mt + ph + 16.0,
            xml_escape(&format_stat(xv))
        );
    }

    // Volcano significance guide line at p = 0.05 (-log10(0.05) ≈ 1.301)
    let sig_y = -0.05_f64.log10();
    if neg_log10_y && sig_y >= y0 && sig_y <= y1 {
        let gy = mt + ph * (1.0 - (sig_y - y0) / y_span);
        let _ = writeln!(
            out,
            r##"<line x1="{ml}" y1="{gy:.1}" x2="{:.1}" y2="{gy:.1}" stroke="#dc2626" stroke-width="1" stroke-dasharray="4 3"/>"##,
            ml + pw
        );
    }

    // Downsample gracefully when plotting > 3,000 points so SVG stays crisp and fast.
    let stride = (n / 3_000).max(1);
    for (idx, &(xv, yv)) in points.iter().enumerate() {
        if idx % stride != 0 {
            continue;
        }
        let px = ml + ((xv - x0) / x_span) * pw;
        let py = mt + ph * (1.0 - (yv - y0) / y_span);
        let fill = if neg_log10_y && yv >= sig_y && xv.abs() >= 1.0 {
            "#dc2626"
        } else if neg_log10_y && yv >= sig_y {
            "#d97706"
        } else {
            "#2563eb"
        };
        let _ = writeln!(
            out,
            r##"<circle cx="{px:.1}" cy="{py:.1}" r="3.2" fill="{fill}" fill-opacity="0.72"/>"##
        );
    }

    // Axes & labels
    let axis_y = mt + ph;
    let _ = writeln!(
        out,
        r##"<line x1="{ml}" y1="{axis_y:.1}" x2="{:.1}" y2="{axis_y:.1}" stroke="#52525b" stroke-width="1"/>"##,
        ml + pw
    );
    let _ = writeln!(
        out,
        r##"<line x1="{ml}" y1="{mt}" x2="{ml}" y2="{axis_y:.1}" stroke="#52525b" stroke-width="1"/>"##
    );
    let _ = writeln!(
        out,
        r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" font-family="sans-serif" font-size="11" fill="#3f3f46">{}</text>"##,
        ml + pw / 2.0,
        h - 14.0,
        xml_escape(x_name)
    );
    let _ = writeln!(
        out,
        r##"<text x="16" y="{:.1}" text-anchor="middle" font-family="sans-serif" font-size="11" fill="#3f3f46" transform="rotate(-90 16 {:.1})">{}</text>"##,
        mt + ph / 2.0,
        mt + ph / 2.0,
        xml_escape(&y_label)
    );
    let _ = writeln!(out, "</svg>");
    Some((title, out))
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_table() -> TableView {
        TableView {
            columns: vec!["gene".into(), "chrom".into(), "length".into(), "padj".into()],
            types: vec!["str", "str", "int", "dbl"],
            rows: vec![
                vec!["TP53".into(), "chr17".into(), "19149".into(), "1e-6".into()],
                vec!["BRCA1".into(), "chr17".into(), "81189".into(), "0.002".into()],
                vec!["EGFR".into(), "chr7".into(), "NA".into(), "0.04".into()],
                vec!["MYC".into(), "chr8".into(), "6001".into(), "0.50".into()],
                vec!["ERBB2".into(), "chr17".into(), "40523".into(), ".".into()],
            ],
            total_rows: 5,
        }
    }

    #[test]
    fn computes_numeric_quartiles_sd_missing_and_histogram() {
        let view = sample_table();
        let all: Vec<usize> = (0..view.rows.len()).collect();
        let summaries = summarize(&view, &all);

        assert_eq!(summaries.len(), 4);

        // `length`: [6001, 19149, 40523, 81189], 1 missing ("NA")
        let length = &summaries[2];
        assert_eq!(length.total, 5);
        assert_eq!(length.non_missing, 4);
        assert_eq!(length.missing, 1);
        assert_eq!(length.unique, 4);
        assert!((length.missing_pct() - 20.0).abs() < 1e-6);

        let ColumnDetail::Numeric(stats) = &length.detail else {
            panic!("expected numeric detail for length");
        };
        assert_eq!(stats.min, 6001.0);
        assert_eq!(stats.max, 81189.0);
        assert!((stats.median - (19149.0 + 40523.0) / 2.0).abs() < 1e-6);
        assert_eq!(stats.bins.len(), HISTOGRAM_BINS);
        assert!(stats.bins.iter().any(|&h| (h - 1.0).abs() < 1e-6));
    }

    #[test]
    fn computes_categorical_top_values_and_updates_on_filtered_subset() {
        let view = sample_table();
        let all: Vec<usize> = (0..view.rows.len()).collect();
        let summaries = summarize(&view, &all);

        let chrom = &summaries[1];
        assert_eq!(chrom.unique, 3);
        let ColumnDetail::Categorical(top) = &chrom.detail else {
            panic!("expected categorical detail for chrom");
        };
        assert_eq!(top[0].value, "chr17");
        assert_eq!(top[0].count, 3);
        assert!((top[0].share - 0.6).abs() < 1e-6);

        // Filtered to only chr17 rows (indices 0, 1, 4):
        let filtered = summarize(&view, &[0, 1, 4]);
        let ColumnDetail::Categorical(filtered_top) = &filtered[1].detail else {
            panic!("expected categorical detail");
        };
        assert_eq!(filtered_top.len(), 1);
        assert_eq!(filtered_top[0].value, "chr17");
        assert_eq!(filtered_top[0].count, 3);
        assert!((filtered_top[0].share - 1.0).abs() < 1e-6);
    }

    #[test]
    fn formats_scientific_pvalues_and_integers_cleanly() {
        assert_eq!(format_stat(0.0), "0");
        assert_eq!(format_stat(1e-6), "1.00e-6");
        assert_eq!(format_stat(19149.0), "19149");
        assert_eq!(format_stat(0.042), "0.042");
        assert_eq!(format_stat(12.345), "12.35");
    }

    #[test]
    fn quick_plot_renders_valid_svg_for_numeric_and_categorical_columns() {
        let view = sample_table();
        let all: Vec<usize> = (0..view.rows.len()).collect();

        let (title_num, svg_num) = quick_plot_svg(&view, &all, 2).expect("numeric quick plot");
        assert!(title_num.contains("length"));
        assert!(svg_num.starts_with("<svg "));
        assert!(svg_num.contains("Distribution of length"));
        assert!(crate::plot_export::png(&svg_num, 1.0).is_ok());

        let (title_cat, svg_cat) = quick_plot_svg(&view, &all, 1).expect("categorical quick plot");
        assert!(title_cat.contains("chrom"));
        assert!(svg_cat.contains("chr17"));
        assert!(svg_cat.contains("Top values of chrom"));
        assert!(crate::plot_export::png(&svg_cat, 1.0).is_ok());

        // Empty row subset returns None.
        assert!(quick_plot_svg(&view, &[], 2).is_none());
    }

    #[test]
    fn scatter_and_volcano_quick_plots_render_valid_svg() {
        let view = sample_table();
        let all: Vec<usize> = (0..view.rows.len()).collect();

        let (title, svg) = scatter_plot_svg(&view, &all, 2, 3, false).expect("scatter svg");
        assert!(title.contains("length vs padj"));
        assert!(svg.contains("Pearson r ="));
        assert!(crate::plot_export::png(&svg, 1.0).is_ok());

        let (vtitle, vsvg) = scatter_plot_svg(&view, &all, 2, 3, true).expect("volcano svg");
        assert!(vtitle.contains("Volcano"));
        assert!(vsvg.contains("-log10(padj)"));
        assert!(crate::plot_export::png(&vsvg, 1.0).is_ok());
    }
}
