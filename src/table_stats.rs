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
}
