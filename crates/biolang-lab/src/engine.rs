//! Pure-Rust Prism-style experiment engine for `biolang-lab`.
//!
//! Backs all four wet-lab study designs (`Column`, `DoseResponseXY`, `Survival`,
//! `Contingency`) with BioLang's deterministic `bl-runtime` statistical builtins,
//! a pure-Rust 4PL Hill nonlinear dose-response fitter, publication-ready SVG
//! figure generation, reproducible `.bl` scripts, and `"Check in R"` verification.

use std::path::Path;

use bl_core::value::Value;
use bl_runtime::epi::call_epi_builtin;
use bl_runtime::stats::call_stats_builtin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudyDesign {
    Column,
    DoseResponseXY,
    Survival,
    Contingency,
}

impl StudyDesign {
    pub fn label(self) -> &'static str {
        match self {
            Self::Column => "Column",
            Self::DoseResponseXY => "XY Dose–Response",
            Self::Survival => "Survival (KM)",
            Self::Contingency => "Contingency (2×2)",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Column => "COL",
            Self::DoseResponseXY => "XY",
            Self::Survival => "KM",
            Self::Contingency => "2×2",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Column => "One-factor replicate groups (t-test / Mann–Whitney / ANOVA / Tukey HSD)",
            Self::DoseResponseXY => "Concentration vs response (4PL Hill IC50/EC50 curve fit + linear)",
            Self::Survival => "Time-to-event curves (Kaplan–Meier + Mantel–Cox Log-Rank test)",
            Self::Contingency => "2×2 counts (Fisher's Exact, Odds Ratio, Risk Ratio, NNT)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExperimentSheet {
    pub id: usize,
    pub title: String,
    pub design: StudyDesign,
    pub columns: Vec<String>,
    /// Row labels used for `Contingency` sheets (e.g. "Treated", "Control").
    pub row_labels: Vec<String>,
    pub rows: Vec<Vec<Option<f64>>>,
    pub source_note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResultTable {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct AnalysisResult {
    pub title: String,
    pub subtitle: String,
    pub tables: Vec<ResultTable>,
    pub notes: Vec<String>,
    pub svg: String,
    pub biolang_code: String,
    pub r_check_code: String,
    pub error: Option<String>,
}

impl ExperimentSheet {
    /// Four realistic starter sheets so wet-lab scientists can explore every
    /// study design immediately on first launch.
    pub fn starter_project() -> Vec<Self> {
        vec![
            Self::sample_column(1),
            Self::sample_dose_response(2),
            Self::sample_survival(3),
            Self::sample_contingency(4),
        ]
    }

    pub fn sample_column(id: usize) -> Self {
        Self {
            id,
            title: "Cytokine IL-6 Assay".into(),
            design: StudyDesign::Column,
            columns: vec!["Vehicle".into(), "Compound A".into(), "Compound B".into()],
            row_labels: Vec::new(),
            rows: vec![
                vec![Some(102.4), Some(68.2), Some(41.5)],
                vec![Some(96.8), Some(72.5), Some(38.9)],
                vec![Some(108.1), Some(64.9), Some(45.2)],
                vec![Some(99.3), Some(70.1), Some(39.7)],
                vec![Some(104.7), Some(66.8), Some(43.1)],
                vec![Some(94.5), Some(74.0), Some(36.8)],
                vec![Some(101.2), Some(69.4), Some(42.0)],
                vec![Some(105.9), Some(65.7), Some(40.4)],
            ],
            source_note: Some("Built-in sample (pg/mL, n=8 replicates per group)".into()),
        }
    }

    pub fn sample_dose_response(id: usize) -> Self {
        Self {
            id,
            title: "Kinase Inhibitor IC50".into(),
            design: StudyDesign::DoseResponseXY,
            columns: vec![
                "Dose_uM".into(),
                "Activity_Rep1".into(),
                "Activity_Rep2".into(),
                "Activity_Rep3".into(),
            ],
            row_labels: Vec::new(),
            rows: vec![
                vec![Some(0.001), Some(99.2), Some(97.8), Some(100.4)],
                vec![Some(0.003), Some(97.5), Some(98.9), Some(96.1)],
                vec![Some(0.01), Some(93.8), Some(95.1), Some(92.4)],
                vec![Some(0.03), Some(85.2), Some(83.6), Some(86.9)],
                vec![Some(0.1), Some(68.4), Some(71.0), Some(66.5)],
                vec![Some(0.3), Some(43.1), Some(40.8), Some(45.3)],
                vec![Some(1.0), Some(20.5), Some(18.9), Some(22.1)],
                vec![Some(3.0), Some(9.8), Some(11.2), Some(8.9)],
                vec![Some(10.0), Some(5.4), Some(6.1), Some(4.8)],
                vec![Some(30.0), Some(3.9), Some(4.5), Some(3.6)],
            ],
            source_note: Some("Built-in 4PL dose-response assay (true IC50 ≈ 0.22 µM)".into()),
        }
    }

    pub fn sample_survival(id: usize) -> Self {
        Self {
            id,
            title: "Xenograft Survival".into(),
            design: StudyDesign::Survival,
            columns: vec!["Day".into(), "Vehicle".into(), "Treated".into()],
            row_labels: Vec::new(),
            rows: vec![
                vec![Some(12.0), Some(1.0), None],
                vec![Some(15.0), Some(1.0), None],
                vec![Some(18.0), Some(1.0), Some(1.0)],
                vec![Some(21.0), Some(1.0), None],
                vec![Some(24.0), Some(0.0), None],
                vec![Some(26.0), Some(1.0), Some(0.0)],
                vec![Some(29.0), Some(1.0), Some(1.0)],
                vec![Some(33.0), Some(1.0), None],
                vec![Some(38.0), Some(1.0), Some(1.0)],
                vec![Some(42.0), None, Some(0.0)],
                vec![Some(47.0), None, Some(1.0)],
                vec![Some(54.0), None, Some(0.0)],
                vec![Some(60.0), None, Some(1.0)],
                vec![Some(65.0), None, Some(0.0)],
            ],
            source_note: Some("Built-in survival table (1 = event, 0 = censored)".into()),
        }
    }

    pub fn sample_contingency(id: usize) -> Self {
        Self {
            id,
            title: "Tumor Response 2×2".into(),
            design: StudyDesign::Contingency,
            columns: vec!["Responder".into(), "Non-Responder".into()],
            row_labels: vec!["Treated".into(), "Control".into()],
            rows: vec![
                vec![Some(24.0), Some(6.0)],
                vec![Some(10.0), Some(20.0)],
            ],
            source_note: Some("Built-in 2×2 contingency table (n=60)".into()),
        }
    }

    /// Serialize the sheet to tab-separated text for copy/paste or live inline editing.
    pub fn to_tsv(&self) -> String {
        let mut out = String::new();
        if self.design == StudyDesign::Contingency {
            out.push_str("Group\t");
        }
        out.push_str(&self.columns.join("\t"));
        out.push('\n');
        for (ri, row) in self.rows.iter().enumerate() {
            if self.design == StudyDesign::Contingency {
                let lbl = self
                    .row_labels
                    .get(ri)
                    .map(String::as_str)
                    .unwrap_or("Row");
                out.push_str(lbl);
                out.push('\t');
            }
            let cells: Vec<String> = row
                .iter()
                .map(|c| match c {
                    Some(v) => format_num_compact(*v),
                    None => String::new(),
                })
                .collect();
            out.push_str(&cells.join("\t"));
            out.push('\n');
        }
        out
    }

    /// Update this sheet from tab- or comma-separated text (e.g. pasted from Excel/Prism).
    pub fn apply_delimited(&mut self, text: &str) -> Result<(), String> {
        let lines: Vec<&str> = text
            .lines()
            .map(|l| l.trim_end_matches('\r'))
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.len() < 2 {
            return Err("Need a header line and at least one data row.".into());
        }
        let delim = if lines[0].contains('\t') { '\t' } else { ',' };
        let header: Vec<String> = lines[0]
            .split(delim)
            .map(|s| s.trim().to_string())
            .collect();
        if header.is_empty() {
            return Err("Header row cannot be empty.".into());
        }

        if self.design == StudyDesign::Contingency && header.len() >= 3 {
            let cols = header[1..].to_vec();
            let mut row_labels = Vec::new();
            let mut rows = Vec::new();
            for line in &lines[1..] {
                let parts: Vec<&str> = line.split(delim).collect();
                row_labels.push(parts.first().copied().unwrap_or("").trim().to_string());
                let mut r = Vec::with_capacity(cols.len());
                for ci in 0..cols.len() {
                    let cell = parts.get(ci + 1).copied().unwrap_or("").trim();
                    r.push(cell.parse::<f64>().ok().filter(|v| v.is_finite()));
                }
                rows.push(r);
            }
            self.columns = cols;
            self.row_labels = row_labels;
            self.rows = rows;
            return Ok(());
        }

        let mut rows = Vec::new();
        for line in &lines[1..] {
            let parts: Vec<&str> = line.split(delim).collect();
            let mut r = Vec::with_capacity(header.len());
            for ci in 0..header.len() {
                let cell = parts.get(ci).copied().unwrap_or("").trim();
                r.push(cell.parse::<f64>().ok().filter(|v| v.is_finite()));
            }
            rows.push(r);
        }
        self.columns = header;
        self.rows = rows;
        Ok(())
    }

    /// Load a `.csv` or `.tsv` file into a new `ExperimentSheet` using `design`.
    pub fn load_delimited_file(
        path: &Path,
        design: StudyDesign,
        id: usize,
    ) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("Experiment {id}"));
        let mut sheet = Self {
            id,
            title,
            design,
            columns: Vec::new(),
            row_labels: Vec::new(),
            rows: Vec::new(),
            source_note: Some(format!("Imported from {}", path.display())),
        };
        sheet.apply_delimited(&text)?;
        Ok(sheet)
    }
}

// ===========================================================================
// Linked Analysis Dispatch
// ===========================================================================

pub fn analyze_sheet(sheet: &ExperimentSheet) -> AnalysisResult {
    match sheet.design {
        StudyDesign::Column => analyze_column(sheet),
        StudyDesign::DoseResponseXY => analyze_dose_response(sheet),
        StudyDesign::Survival => analyze_survival(sheet),
        StudyDesign::Contingency => analyze_contingency(sheet),
    }
}

fn rec_f(val: &Value, key: &str) -> f64 {
    match val {
        Value::Record(m) | Value::Map(m) => match m.get(key) {
            Some(Value::Float(f)) => *f,
            Some(Value::Int(i)) => *i as f64,
            _ => f64::NAN,
        },
        _ => f64::NAN,
    }
}

fn f4(x: f64) -> String {
    if x.is_finite() {
        format!("{x:.4}")
    } else {
        "—".into()
    }
}

fn fmt_p(p: f64) -> String {
    if !p.is_finite() {
        "—".into()
    } else if p < 0.0001 {
        "< 0.0001".into()
    } else {
        format!("{p:.4}")
    }
}

fn format_num_compact(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e12 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn mean_sd(vals: &[f64]) -> (f64, f64) {
    if vals.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    let n = vals.len() as f64;
    let m = vals.iter().sum::<f64>() / n;
    if vals.len() < 2 {
        return (m, 0.0);
    }
    let var = vals.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0);
    (m, var.sqrt())
}

fn median_iqr(vals: &[f64]) -> (f64, f64) {
    if vals.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q = |p: f64| -> f64 {
        let pos = p * (s.len() - 1) as f64;
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        let frac = pos - lo as f64;
        s[lo] + frac * (s[hi] - s[lo])
    };
    (q(0.5), q(0.75) - q(0.25))
}

fn f64_list(vals: &[f64]) -> Value {
    Value::List(vals.iter().map(|&x| Value::Float(x)).collect::<Vec<_>>().into())
}

// ===========================================================================
// 1. Column (One-Factor) Analysis + Bar/Dot SVG
// ===========================================================================

fn analyze_column(sheet: &ExperimentSheet) -> AnalysisResult {
    let mut groups: Vec<(String, Vec<f64>)> = Vec::new();
    for (ci, name) in sheet.columns.iter().enumerate() {
        let vals: Vec<f64> = sheet
            .rows
            .iter()
            .filter_map(|r| r.get(ci).copied().flatten())
            .filter(|v| v.is_finite())
            .collect();
        if !vals.is_empty() {
            groups.push((name.clone(), vals));
        }
    }
    if groups.is_empty() {
        return err_result(&sheet.title, "No numeric replicate values found.");
    }

    // Group summary table
    let summary_rows: Vec<Vec<String>> = groups
        .iter()
        .map(|(name, vals)| {
            let (m, sd) = mean_sd(vals);
            let sem = if vals.len() > 1 {
                sd / (vals.len() as f64).sqrt()
            } else {
                0.0
            };
            let (med, iqr) = median_iqr(vals);
            vec![
                name.clone(),
                vals.len().to_string(),
                f4(m),
                f4(sd),
                f4(sem),
                f4(med),
                f4(iqr),
            ]
        })
        .collect();

    let mut tables = vec![ResultTable {
        title: "Group Summary Statistics".into(),
        columns: vec![
            "Group".into(),
            "n".into(),
            "Mean".into(),
            "SD".into(),
            "SEM".into(),
            "Median".into(),
            "IQR".into(),
        ],
        rows: summary_rows,
    }];

    let mut notes = Vec::new();
    let mut bl_lines = vec!["# Generated by BioLang Lab — Column Comparison".to_string()];
    let mut r_lines = vec!["# Check in R (base stats)".to_string()];
    let mut headline_p: Option<String> = None;

    for (gi, (name, vals)) in groups.iter().enumerate() {
        let arr: Vec<String> = vals.iter().map(|v| format_num_compact(*v)).collect();
        bl_lines.push(format!("let g{gi} = [{}] # {name}", arr.join(", ")));
        r_lines.push(format!("g{gi} <- c({}) # {name}", arr.join(", ")));
    }

    if groups.len() == 2 {
        let a = f64_list(&groups[0].1);
        let b = f64_list(&groups[1].1);
        let mut test_rows = Vec::new();
        if let Ok(tt) = call_stats_builtin("ttest", vec![a.clone(), b.clone()]) {
            let p = rec_f(&tt, "p_value");
            headline_p = Some(format!("Welch t-test p = {}", fmt_p(p)));
            test_rows.push(vec![
                "Welch Two-Sample t-test".into(),
                format!("t = {}", f4(rec_f(&tt, "t_statistic"))),
                format!("df = {:.2}", rec_f(&tt, "df")),
                fmt_p(p),
                format!("Cohen's d = {}", f4(rec_f(&tt, "cohens_d"))),
            ]);
        }
        if let Ok(mw) = call_stats_builtin("wilcoxon", vec![a, b]) {
            test_rows.push(vec![
                "Mann–Whitney / Wilcoxon".into(),
                format!("W = {}", f4(rec_f(&mw, "statistic"))),
                "—".into(),
                fmt_p(rec_f(&mw, "p_value")),
                "—".into(),
            ]);
        }
        tables.push(ResultTable {
            title: format!("Two-Group Comparison ({} vs {})", groups[0].0, groups[1].0),
            columns: vec![
                "Test".into(),
                "Statistic".into(),
                "df".into(),
                "p-value".into(),
                "Effect Size".into(),
            ],
            rows: test_rows,
        });
        bl_lines.push("ttest(g0, g1)".into());
        bl_lines.push("wilcoxon(g0, g1)".into());
        r_lines.push("t.test(g0, g1, var.equal = FALSE)".into());
        r_lines.push("wilcox.test(g0, g1)".into());
    } else if groups.len() >= 3 {
        let group_list = Value::List(
            groups
                .iter()
                .map(|(_, v)| f64_list(v))
                .collect::<Vec<_>>()
                .into(),
        );
        let mut omnibus_rows = Vec::new();
        if let Ok(av) = call_stats_builtin("anova", vec![group_list.clone()]) {
            let p = rec_f(&av, "p_value");
            headline_p = Some(format!("One-way ANOVA p = {}", fmt_p(p)));
            omnibus_rows.push(vec![
                "One-Way ANOVA (equal var)".into(),
                format!("F = {}", f4(rec_f(&av, "f_statistic"))),
                format!(
                    "{:.0}, {:.0}",
                    rec_f(&av, "df_between"),
                    rec_f(&av, "df_within")
                ),
                fmt_p(p),
                format!("ω² = {}", f4(rec_f(&av, "omega_squared"))),
            ]);
        }
        if let Ok(kw) = call_stats_builtin("kruskal_wallis", vec![group_list.clone()]) {
            omnibus_rows.push(vec![
                "Kruskal–Wallis Rank Sum".into(),
                format!("H = {}", f4(rec_f(&kw, "h_statistic"))),
                format!("{}", rec_f(&kw, "df") as i64),
                fmt_p(rec_f(&kw, "p_value")),
                format!("ε² = {}", f4(rec_f(&kw, "epsilon_squared"))),
            ]);
        }
        tables.push(ResultTable {
            title: "Omnibus Group Tests".into(),
            columns: vec![
                "Test".into(),
                "Statistic".into(),
                "df".into(),
                "p-value".into(),
                "Effect Size".into(),
            ],
            rows: omnibus_rows,
        });

        // Post-hoc Tukey HSD
        if let Ok(Value::Record(tuk)) = call_stats_builtin("tukey_hsd", vec![group_list]) {
            if let Some(Value::List(comps)) = tuk.get("comparisons") {
                let mut rows = Vec::new();
                for c in comps.iter() {
                    let ga = rec_f(c, "group_a") as usize;
                    let gb = rec_f(c, "group_b") as usize;
                    let la = groups.get(ga).map(|g| g.0.as_str()).unwrap_or("A");
                    let lb = groups.get(gb).map(|g| g.0.as_str()).unwrap_or("B");
                    rows.push(vec![
                        format!("{la} vs {lb}"),
                        f4(rec_f(c, "mean_diff")),
                        format!(
                            "({}, {})",
                            f4(rec_f(c, "confidence_lower")),
                            f4(rec_f(c, "confidence_upper"))
                        ),
                        fmt_p(rec_f(c, "p_value")),
                    ]);
                }
                if !rows.is_empty() {
                    tables.push(ResultTable {
                        title: "Tukey HSD Post-Hoc Pairwise Comparisons".into(),
                        columns: vec![
                            "Contrast".into(),
                            "Mean Diff".into(),
                            "95% CI".into(),
                            "Adj. p-value".into(),
                        ],
                        rows,
                    });
                }
            }
        }

        let gnames: Vec<String> = (0..groups.len()).map(|i| format!("g{i}")).collect();
        bl_lines.push(format!("let groups = [{}]", gnames.join(", ")));
        bl_lines.push("anova(groups)".into());
        bl_lines.push("kruskal_wallis(groups)".into());
        bl_lines.push("tukey_hsd(groups)".into());

        let r_vals = gnames.join(", ");
        let r_grp: Vec<String> = groups
            .iter()
            .enumerate()
            .map(|(i, (name, v))| format!("rep({name:?}, {})", v.len()).replace(&format!("g{i}"), ""))
            .collect();
        r_lines.push(format!("df <- data.frame(y = c({r_vals}), g = factor(c({})))", r_grp.join(", ")));
        r_lines.push("summary(aov(y ~ g, data = df))".into());
        r_lines.push("TukeyHSD(aov(y ~ g, data = df))".into());
        r_lines.push("kruskal.test(y ~ g, data = df)".into());
    }

    if let Some(hp) = &headline_p {
        notes.push(format!("Primary test: {hp}"));
    }
    notes.push("Bars show group mean ± SD; dots show every individual replicate.".into());

    let svg = svg_column_plot(&sheet.title, &groups, headline_p.as_deref());
    AnalysisResult {
        title: format!("{} — Column Analysis", sheet.title),
        subtitle: format!("{} groups · {} total replicates", groups.len(), groups.iter().map(|g| g.1.len()).sum::<usize>()),
        tables,
        notes,
        svg,
        biolang_code: bl_lines.join("\n"),
        r_check_code: r_lines.join("\n"),
        error: None,
    }
}

// ===========================================================================
// 2. XY Dose–Response (4PL Hill Nonlinear Curve Fit + Linear) + SVG
// ===========================================================================

#[derive(Debug, Clone)]
pub struct FourPlFit {
    pub bottom: f64,
    pub top: f64,
    pub log10_ic50: f64,
    pub ic50: f64,
    pub hill_slope: f64,
    pub r_squared: f64,
    pub rmse: f64,
}

fn four_pl_eval(log10_x: f64, bottom: f64, top: f64, log10_ic50: f64, hill: f64) -> f64 {
    let exponent = ((log10_ic50 - log10_x) * hill).clamp(-40.0, 40.0);
    bottom + (top - bottom) / (1.0 + 10.0_f64.powf(exponent))
}

/// Deterministic multi-start Nelder–Mead 4PL Hill fit in log10-dose space.
/// Handles both inhibition (descending, Hill < 0) and activation (ascending, Hill > 0).
pub fn fit_four_pl(xs: &[f64], ys: &[f64]) -> Option<FourPlFit> {
    let pairs: Vec<(f64, f64)> = xs
        .iter()
        .zip(ys.iter())
        .filter(|(&x, &y)| x > 0.0 && x.is_finite() && y.is_finite())
        .map(|(&x, &y)| (x.log10(), y))
        .collect();
    if pairs.len() < 4 {
        return None;
    }

    let y_min = pairs.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let y_max = pairs.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let x_min = pairs.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let x_max = pairs.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let x_mid = 0.5 * (x_min + x_max);
    let y_span = (y_max - y_min).max(1e-6);

    let sse = |p: &[f64; 4]| -> f64 {
        if !p.iter().all(|v| v.is_finite()) || p[3].abs() > 15.0 {
            return 1e30;
        }
        let mut s = 0.0;
        for &(lx, y) in &pairs {
            let pred = four_pl_eval(lx, p[0], p[1], p[2], p[3]);
            let d = y - pred;
            s += d * d;
        }
        s
    };

    // Try several starting points (descending & ascending Hill slopes, multiple log10_ic50 guesses)
    let mut best_p = [y_min, y_max, x_mid, -1.0];
    let mut best_sse = sse(&best_p);

    for &hill0 in &[-1.0_f64, 1.0, -2.0, 2.0] {
        for &frac in &[0.25_f64, 0.5, 0.75] {
            let lx0 = x_min + frac * (x_max - x_min);
            let start = [y_min, y_max, lx0, hill0];
            let (cand, cand_sse) = nelder_mead_4d(
                start,
                [y_span * 0.1, y_span * 0.1, (x_max - x_min).max(0.5) * 0.25, 0.5],
                &sse,
                800,
            );
            if cand_sse < best_sse {
                best_sse = cand_sse;
                best_p = cand;
            }
        }
    }

    let y_mean = pairs.iter().map(|p| p.1).sum::<f64>() / pairs.len() as f64;
    let sst: f64 = pairs.iter().map(|p| (p.1 - y_mean).powi(2)).sum();
    let r_squared = if sst > 0.0 { 1.0 - best_sse / sst } else { 1.0 };
    let rmse = (best_sse / pairs.len() as f64).sqrt();

    Some(FourPlFit {
        bottom: best_p[0],
        top: best_p[1],
        log10_ic50: best_p[2],
        ic50: 10.0_f64.powf(best_p[2]),
        hill_slope: best_p[3],
        r_squared,
        rmse,
    })
}

fn nelder_mead_4d(
    start: [f64; 4],
    step: [f64; 4],
    f: &impl Fn(&[f64; 4]) -> f64,
    max_iter: usize,
) -> ([f64; 4], f64) {
    let mut simplex = [[0.0; 4]; 5];
    let mut vals = [0.0; 5];
    simplex[0] = start;
    vals[0] = f(&simplex[0]);
    for i in 0..4 {
        let mut v = start;
        v[i] += step[i];
        simplex[i + 1] = v;
        vals[i + 1] = f(&v);
    }

    for _ in 0..max_iter {
        // Sort simplex vertices by objective value
        let mut order = [0, 1, 2, 3, 4];
        order.sort_by(|&a, &b| {
            vals[a]
                .partial_cmp(&vals[b])
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let s_copy = simplex;
        let v_copy = vals;
        for (dst, &src) in order.iter().enumerate() {
            simplex[dst] = s_copy[src];
            vals[dst] = v_copy[src];
        }
        if (vals[4] - vals[0]).abs() < 1e-12 {
            break;
        }

        // Centroid of best 4 vertices
        let mut centroid = [0.0; 4];
        for i in 0..4 {
            for j in 0..4 {
                centroid[j] += simplex[i][j] * 0.25;
            }
        }

        // Reflection
        let mut xr = [0.0; 4];
        for j in 0..4 {
            xr[j] = centroid[j] + (centroid[j] - simplex[4][j]);
        }
        let fr = f(&xr);
        if fr < vals[3] && fr >= vals[0] {
            simplex[4] = xr;
            vals[4] = fr;
            continue;
        }

        // Expansion
        if fr < vals[0] {
            let mut xe = [0.0; 4];
            for j in 0..4 {
                xe[j] = centroid[j] + 2.0 * (xr[j] - centroid[j]);
            }
            let fe = f(&xe);
            if fe < fr {
                simplex[4] = xe;
                vals[4] = fe;
            } else {
                simplex[4] = xr;
                vals[4] = fr;
            }
            continue;
        }

        // Contraction
        let mut xc = [0.0; 4];
        for j in 0..4 {
            xc[j] = centroid[j] + 0.5 * (simplex[4][j] - centroid[j]);
        }
        let fc = f(&xc);
        if fc < vals[4] {
            simplex[4] = xc;
            vals[4] = fc;
            continue;
        }

        // Shrink
        for i in 1..5 {
            for j in 0..4 {
                simplex[i][j] = simplex[0][j] + 0.5 * (simplex[i][j] - simplex[0][j]);
            }
            vals[i] = f(&simplex[i]);
        }
    }

    (simplex[0], vals[0])
}

fn analyze_dose_response(sheet: &ExperimentSheet) -> AnalysisResult {
    if sheet.columns.len() < 2 {
        return err_result(&sheet.title, "XY Dose–Response needs an X column and at least one Y column.");
    }
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let mut grouped_means: Vec<(f64, f64, f64)> = Vec::new();

    for row in &sheet.rows {
        let Some(x) = row.first().copied().flatten() else {
            continue;
        };
        if !x.is_finite() {
            continue;
        }
        let y_reps: Vec<f64> = row[1..]
            .iter()
            .filter_map(|&v| v)
            .filter(|v| v.is_finite())
            .collect();
        if y_reps.is_empty() {
            continue;
        }
        let (ym, ysd) = mean_sd(&y_reps);
        grouped_means.push((x, ym, ysd));
        for y in y_reps {
            xs.push(x);
            ys.push(y);
        }
    }

    if xs.len() < 4 {
        return err_result(&sheet.title, "Need at least 4 valid (X, Y) data points.");
    }

    let fit_4pl = fit_four_pl(&xs, &ys);
    let mut tables = Vec::new();
    let mut notes = Vec::new();

    if let Some(fit) = &fit_4pl {
        tables.push(ResultTable {
            title: "4-Parameter Logistic (Hill) Nonlinear Fit".into(),
            columns: vec!["Parameter".into(), "Best-Fit Estimate".into()],
            rows: vec![
                vec!["IC50 / EC50".into(), format!("{:.4}", fit.ic50)],
                vec!["log10(IC50)".into(), f4(fit.log10_ic50)],
                vec!["Bottom plateau".into(), f4(fit.bottom)],
                vec!["Top plateau".into(), f4(fit.top)],
                vec!["Hill Slope".into(), f4(fit.hill_slope)],
                vec!["R² (goodness of fit)".into(), f4(fit.r_squared)],
                vec!["RMSE".into(), f4(fit.rmse)],
            ],
        });
        notes.push(format!(
            "Best-fit IC50/EC50 = {:.4} (log10 = {:.4}), Hill slope = {:.3}, R² = {:.4}.",
            fit.ic50, fit.log10_ic50, fit.hill_slope, fit.r_squared
        ));
    }

    // Also include linear regression (via BioLang's lm builtin)
    if let Ok(lm_res) = call_stats_builtin("lm", vec![f64_list(&xs), f64_list(&ys)]) {
        tables.push(ResultTable {
            title: "Linear Regression (for reference)".into(),
            columns: vec!["Metric".into(), "Value".into()],
            rows: vec![
                vec!["Slope".into(), f4(rec_f(&lm_res, "slope"))],
                vec!["Intercept".into(), f4(rec_f(&lm_res, "intercept"))],
                vec!["R²".into(), f4(rec_f(&lm_res, "r_squared"))],
                vec!["p-value".into(), fmt_p(rec_f(&lm_res, "p_value"))],
            ],
        });
    }

    let xs_str: Vec<String> = xs.iter().map(|v| format_num_compact(*v)).collect();
    let ys_str: Vec<String> = ys.iter().map(|v| format_num_compact(*v)).collect();

    let bl_code = format!(
        concat!(
            "# Generated by BioLang Lab — XY Dose-Response\n",
            "let x = [{xs}]\n",
            "let y = [{ys}]\n",
            "let lin = lm(x, y)\n",
            "print(\"Linear fit:\", lin)\n",
            "lin\n"
        ),
        xs = xs_str.join(", "),
        ys = ys_str.join(", ")
    );
    let r_code = format!(
        concat!(
            "# Check in R (4PL Hill curve via `drc` + linear via base `lm`)\n",
            "x <- c({xs})\n",
            "y <- c({ys})\n",
            "library(drc)\n",
            "fit <- drm(y ~ x, fct = LL.4(names = c(\"Hill\", \"Bottom\", \"Top\", \"IC50\")))\n",
            "summary(fit)\n",
            "ED(fit, 50, interval = \"delta\")\n"
        ),
        xs = xs_str.join(", "),
        ys = ys_str.join(", ")
    );

    let x_label = sheet.columns.first().map(String::as_str).unwrap_or("Dose");
    let y_label = sheet
        .columns
        .get(1)
        .map(String::as_str)
        .unwrap_or("Response");
    let svg = svg_dose_response_plot(&sheet.title, x_label, y_label, &xs, &ys, &grouped_means, fit_4pl.as_ref());

    AnalysisResult {
        title: format!("{} — Dose–Response Fit", sheet.title),
        subtitle: format!("{} total points across {} concentrations", xs.len(), grouped_means.len()),
        tables,
        notes,
        svg,
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

// ===========================================================================
// 3. Survival (Kaplan–Meier + Log-Rank) + Step-Curve SVG
// ===========================================================================

struct KmCurve {
    name: String,
    times: Vec<f64>,
    survival: Vec<f64>,
    censored_times: Vec<f64>,
    n_subjects: usize,
    n_events: usize,
    median_survival: Option<f64>,
}

fn analyze_survival(sheet: &ExperimentSheet) -> AnalysisResult {
    if sheet.columns.len() < 2 {
        return err_result(&sheet.title, "Survival sheet needs a Time column and 1+ group event columns.");
    }

    let mut curves: Vec<KmCurve> = Vec::new();
    let mut all_times = Vec::new();
    let mut all_events = Vec::new();
    let mut all_groups = Vec::new();

    for (ci, gname) in sheet.columns.iter().enumerate().skip(1) {
        let mut g_times = Vec::new();
        let mut g_events = Vec::new();
        let mut censored_times = Vec::new();
        for row in &sheet.rows {
            let (Some(t), Some(ev)) = (
                row.first().copied().flatten(),
                row.get(ci).copied().flatten(),
            ) else {
                continue;
            };
            if !t.is_finite() || !ev.is_finite() {
                continue;
            }
            let is_event = ev != 0.0;
            g_times.push(t);
            g_events.push(is_event);
            if !is_event {
                censored_times.push(t);
            }
            all_times.push(Value::Float(t));
            all_events.push(Value::Int(i64::from(is_event)));
            all_groups.push(Value::Str(gname.clone()));
        }
        if g_times.is_empty() {
            continue;
        }
        let n_subjects = g_times.len();
        let n_events = g_events.iter().filter(|&&e| e).count();
        let km_val = call_stats_builtin(
            "kaplan_meier",
            vec![
                f64_list(&g_times),
                Value::List(g_events.iter().map(|&e| Value::Bool(e)).collect::<Vec<_>>().into()),
            ],
        );
        if let Ok(Value::Record(rec)) = km_val {
            let times: Vec<f64> = match rec.get("times") {
                Some(Value::List(l)) => l
                    .iter()
                    .filter_map(|v| match v {
                        Value::Float(f) => Some(*f),
                        Value::Int(i) => Some(*i as f64),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let survival: Vec<f64> = match rec.get("survival") {
                Some(Value::List(l)) => l
                    .iter()
                    .filter_map(|v| match v {
                        Value::Float(f) => Some(*f),
                        Value::Int(i) => Some(*i as f64),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let median_survival = times
                .iter()
                .zip(survival.iter())
                .find(|(_, &s)| s <= 0.5)
                .map(|(&t, _)| t);
            curves.push(KmCurve {
                name: gname.clone(),
                times,
                survival,
                censored_times,
                n_subjects,
                n_events,
                median_survival,
            });
        }
    }

    if curves.is_empty() {
        return err_result(&sheet.title, "No valid survival (time, event) observations found.");
    }

    let mut tables = vec![ResultTable {
        title: "Kaplan–Meier Group Summary".into(),
        columns: vec![
            "Group".into(),
            "Subjects (n)".into(),
            "Events".into(),
            "Censored".into(),
            "Median Survival".into(),
        ],
        rows: curves
            .iter()
            .map(|c| {
                vec![
                    c.name.clone(),
                    c.n_subjects.to_string(),
                    c.n_events.to_string(),
                    (c.n_subjects - c.n_events).to_string(),
                    c.median_survival
                        .map(|m| format!("{m:.2}"))
                        .unwrap_or_else(|| "Not reached".into()),
                ]
            })
            .collect(),
    }];

    let mut headline_p = None;
    if curves.len() >= 2 {
        if let Ok(lr) = call_stats_builtin(
            "log_rank_test",
            vec![
                Value::List(all_times.clone().into()),
                Value::List(all_events.clone().into()),
                Value::List(all_groups.clone().into()),
            ],
        ) {
            let chi2 = rec_f(&lr, "chi2").max(rec_f(&lr, "statistic"));
            let p = rec_f(&lr, "p_value");
            headline_p = Some(format!("Log-rank p = {}", fmt_p(p)));
            tables.push(ResultTable {
                title: "Mantel–Cox Log-Rank Test".into(),
                columns: vec!["Metric".into(), "Value".into()],
                rows: vec![
                    vec!["χ² Statistic".into(), f4(chi2)],
                    vec!["df".into(), (curves.len() - 1).to_string()],
                    vec!["p-value".into(), fmt_p(p)],
                ],
            });
        }
    }

    let t_str: Vec<String> = all_times
        .iter()
        .map(|v| match v {
            Value::Float(f) => format_num_compact(*f),
            _ => "0".into(),
        })
        .collect();
    let e_str: Vec<String> = all_events
        .iter()
        .map(|v| match v {
            Value::Int(i) => i.to_string(),
            _ => "0".into(),
        })
        .collect();
    let g_str: Vec<String> = all_groups
        .iter()
        .map(|v| match v {
            Value::Str(s) => format!("{s:?}"),
            _ => "\"\"".into(),
        })
        .collect();

    let bl_code = format!(
        concat!(
            "# Generated by BioLang Lab — Kaplan-Meier & Log-Rank\n",
            "let times  = [{t}]\n",
            "let events = [{e}]\n",
            "let groups = [{g}]\n",
            "log_rank_test(times, events, groups)\n"
        ),
        t = t_str.join(", "),
        e = e_str.join(", "),
        g = g_str.join(", ")
    );
    let r_code = format!(
        concat!(
            "# Check in R (using `survival` package)\n",
            "library(survival)\n",
            "df <- data.frame(time = c({t}), event = c({e}), group = factor(c({g})))\n",
            "fit <- survfit(Surv(time, event) ~ group, data = df)\n",
            "print(fit)\n",
            "survdiff(Surv(time, event) ~ group, data = df)\n"
        ),
        t = t_str.join(", "),
        e = e_str.join(", "),
        g = g_str.join(", ")
    );

    let time_label = sheet.columns.first().map(String::as_str).unwrap_or("Time");
    let svg = svg_km_plot(&sheet.title, time_label, &curves, headline_p.as_deref());

    AnalysisResult {
        title: format!("{} — Survival Analysis", sheet.title),
        subtitle: format!("{} groups · {} total subjects", curves.len(), all_times.len()),
        tables,
        notes: vec![
            "Tick marks (+) indicate right-censored observations (0).".into(),
            "Curves are computed directly by BioLang's Kaplan–Meier estimator.".into(),
        ],
        svg,
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

// ===========================================================================
// 4. Contingency (2×2) Analysis + Stacked Proportion Bar SVG
// ===========================================================================

fn analyze_contingency(sheet: &ExperimentSheet) -> AnalysisResult {
    if sheet.rows.len() < 2 || sheet.columns.len() < 2 {
        return err_result(&sheet.title, "Contingency analysis requires a 2×2 table of non-negative counts.");
    }
    let a = sheet.rows[0].first().copied().flatten().unwrap_or(0.0).max(0.0).round() as i64;
    let b = sheet.rows[0].get(1).copied().flatten().unwrap_or(0.0).max(0.0).round() as i64;
    let c = sheet.rows[1].first().copied().flatten().unwrap_or(0.0).max(0.0).round() as i64;
    let d = sheet.rows[1].get(1).copied().flatten().unwrap_or(0.0).max(0.0).round() as i64;

    let r0 = sheet.row_labels.first().map(String::as_str).unwrap_or("Group 1");
    let r1 = sheet.row_labels.get(1).map(String::as_str).unwrap_or("Group 2");
    let c0 = sheet.columns.first().map(String::as_str).unwrap_or("Outcome +");
    let c1 = sheet.columns.get(1).map(String::as_str).unwrap_or("Outcome -");

    let args = vec![Value::Int(a), Value::Int(b), Value::Int(c), Value::Int(d)];
    let fisher = call_stats_builtin("fisher_exact", args.clone());
    let or_res = call_epi_builtin("odds_ratio", args.clone());
    let rr_res = call_epi_builtin("risk_ratio", args.clone());
    let ar_res = call_epi_builtin("attributable_risk", args);

    let mut effect_rows = Vec::new();
    let mut headline_p = None;
    if let Ok(fe) = &fisher {
        let p = rec_f(fe, "p_value");
        headline_p = Some(format!("Fisher's exact p = {}", fmt_p(p)));
        effect_rows.push(vec![
            "Fisher's Exact (Conditional MLE OR)".into(),
            f4(rec_f(fe, "conditional_odds_ratio")),
            format!(
                "({}, {})",
                f4(rec_f(fe, "conditional_confidence_lower")),
                f4(rec_f(fe, "conditional_confidence_upper"))
            ),
            fmt_p(p),
        ]);
    }
    if let Ok(orv) = &or_res {
        effect_rows.push(vec![
            "Odds Ratio (Sample / Wald)".into(),
            f4(rec_f(orv, "odds_ratio")),
            format!("({}, {})", f4(rec_f(orv, "ci_lower")), f4(rec_f(orv, "ci_upper"))),
            fmt_p(rec_f(orv, "p_value")),
        ]);
    }
    if let Ok(rrv) = &rr_res {
        effect_rows.push(vec![
            "Risk Ratio (Katz)".into(),
            f4(rec_f(rrv, "risk_ratio")),
            format!("({}, {})", f4(rec_f(rrv, "ci_lower")), f4(rec_f(rrv, "ci_upper"))),
            fmt_p(rec_f(rrv, "p_value")),
        ]);
    }
    if let Ok(arv) = &ar_res {
        effect_rows.push(vec![
            "Risk Difference (AR)".into(),
            f4(rec_f(arv, "risk_diff")),
            format!("({}, {})", f4(rec_f(arv, "ci_lower")), f4(rec_f(arv, "ci_upper"))),
            "—".into(),
        ]);
        effect_rows.push(vec![
            "Number Needed to Treat (NNT)".into(),
            f4(rec_f(arv, "nnt")),
            "—".into(),
            "—".into(),
        ]);
    }

    let tables = vec![ResultTable {
        title: "2×2 Association & Exact Inference".into(),
        columns: vec![
            "Measure".into(),
            "Estimate".into(),
            "95% CI".into(),
            "p-value".into(),
        ],
        rows: effect_rows,
    }];

    let bl_code = format!(
        concat!(
            "# Generated by BioLang Lab — 2x2 Contingency\n",
            "let fe = fisher_exact({a}, {b}, {c}, {d})\n",
            "let or_res = odds_ratio({a}, {b}, {c}, {d})\n",
            "let rr_res = risk_ratio({a}, {b}, {c}, {d})\n",
            "let ar_res = attributable_risk({a}, {b}, {c}, {d})\n",
            "[fe, or_res, rr_res, ar_res]\n"
        ),
        a = a,
        b = b,
        c = c,
        d = d
    );
    let r_code = format!(
        concat!(
            "# Check in R (exact match with BioLang fisher_exact & odds_ratio)\n",
            "m <- matrix(c({a}, {c}, {b}, {d}), nrow = 2)\n",
            "fisher.test(m)\n",
            "chisq.test(m, correct = FALSE)\n",
            "# library(epitools); oddsratio.wald(matrix(c({d}, {b}, {c}, {a}), 2))\n"
        ),
        a = a,
        b = b,
        c = c,
        d = d
    );

    let svg = svg_contingency_plot(&sheet.title, r0, r1, c0, c1, a, b, c, d, headline_p.as_deref());

    AnalysisResult {
        title: format!("{} — Contingency Analysis", sheet.title),
        subtitle: format!("n = {} ({r0}: {a}/{}, {r1}: {c}/{})", a + b + c + d, a + b, c + d),
        tables,
        notes: vec![
            "Reports both R's conditional MLE OR (exact CI) and Wald sample OR.".into(),
        ],
        svg,
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

fn err_result(title: &str, msg: &str) -> AnalysisResult {
    AnalysisResult {
        title: title.to_string(),
        subtitle: String::new(),
        tables: Vec::new(),
        notes: Vec::new(),
        svg: String::new(),
        biolang_code: String::new(),
        r_check_code: String::new(),
        error: Some(msg.to_string()),
    }
}

// ===========================================================================
// Publication-Ready SVG Generators (clean white background, crisp typography)
// ===========================================================================

const PALETTE: &[&str] = &["#2563eb", "#dc2626", "#059669", "#7c3aed", "#d97706", "#0891b2"];

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn svg_column_plot(title: &str, groups: &[(String, Vec<f64>)], badge: Option<&str>) -> String {
    let (w, h) = (640.0_f64, 360.0_f64);
    let (ml, mr, mt, mb) = (64.0, 24.0, 46.0, 56.0);
    let pw = w - ml - mr;
    let ph = h - mt - mb;

    let mut y_max = 0.0_f64;
    let mut y_min = 0.0_f64;
    for (_, vals) in groups {
        let (m, sd) = mean_sd(vals);
        y_max = y_max.max(m + sd);
        y_min = y_min.min(m - sd);
        for &v in vals {
            y_max = y_max.max(v);
            y_min = y_min.min(v);
        }
    }
    let y_hi = (y_max * 1.15).max(1.0);
    let y_lo = if y_min < 0.0 { y_min * 1.15 } else { 0.0 };
    let y_to_px = |y: f64| mt + ph - ((y - y_lo) / (y_hi - y_lo).max(1e-9)) * ph;

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" style=\"font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;\">\n"
    );
    s.push_str(&format!("<rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>\n"));
    s.push_str(&format!(
        "<text x=\"{ml}\" y=\"26\" font-size=\"15\" font-weight=\"600\" fill=\"#0f172a\">{}</text>\n",
        xml_esc(title)
    ));
    if let Some(b) = badge {
        s.push_str(&format!(
            "<text x=\"{}\" y=\"26\" text-anchor=\"end\" font-size=\"12\" fill=\"#475569\">{}</text>\n",
            w - mr,
            xml_esc(b)
        ));
    }

    // Y gridlines & ticks
    for ti in 0..=4 {
        let yv = y_lo + (ti as f64 / 4.0) * (y_hi - y_lo);
        let py = y_to_px(yv);
        s.push_str(&format!(
            "<line x1=\"{ml}\" y1=\"{py:.1}\" x2=\"{}\" y2=\"{py:.1}\" stroke=\"#e2e8f0\" stroke-width=\"1\"/>\n",
            w - mr
        ));
        s.push_str(&format!(
            "<text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"11\" fill=\"#64748b\">{yv:.1}</text>\n",
            ml - 8.0,
            py + 4.0
        ));
    }
    // Axes
    let y0 = y_to_px(0.0_f64.clamp(y_lo, y_hi));
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{mt}\" x2=\"{ml}\" y2=\"{}\" stroke=\"#334155\" stroke-width=\"1.4\"/>\n",
        mt + ph
    ));
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{y0:.1}\" x2=\"{}\" y2=\"{y0:.1}\" stroke=\"#334155\" stroke-width=\"1.4\"/>\n",
        w - mr
    ));

    let slot_w = pw / groups.len().max(1) as f64;
    let bar_w = (slot_w * 0.46).min(76.0);
    for (gi, (name, vals)) in groups.iter().enumerate() {
        let cx = ml + slot_w * (gi as f64 + 0.5);
        let (m, sd) = mean_sd(vals);
        let color = PALETTE[gi % PALETTE.len()];
        let ym = y_to_px(m);
        let top = ym.min(y0);
        let bh = (y0 - ym).abs();

        // Bar
        s.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{top:.1}\" width=\"{bar_w:.1}\" height=\"{bh:.1}\" fill=\"{color}\" fill-opacity=\"0.22\" stroke=\"{color}\" stroke-width=\"1.8\" rx=\"3\"/>\n",
            cx - bar_w * 0.5
        ));
        // Mean ± SD error bar
        let y_hi_e = y_to_px(m + sd);
        let y_lo_e = y_to_px(m - sd);
        s.push_str(&format!(
            "<line x1=\"{cx:.1}\" y1=\"{y_hi_e:.1}\" x2=\"{cx:.1}\" y2=\"{y_lo_e:.1}\" stroke=\"#0f172a\" stroke-width=\"1.6\"/>\n"
        ));
        s.push_str(&format!(
            "<line x1=\"{:.1}\" y1=\"{y_hi_e:.1}\" x2=\"{:.1}\" y2=\"{y_hi_e:.1}\" stroke=\"#0f172a\" stroke-width=\"1.6\"/>\n",
            cx - 7.0, cx + 7.0
        ));
        s.push_str(&format!(
            "<line x1=\"{:.1}\" y1=\"{y_lo_e:.1}\" x2=\"{:.1}\" y2=\"{y_lo_e:.1}\" stroke=\"#0f172a\" stroke-width=\"1.6\"/>\n",
            cx - 7.0, cx + 7.0
        ));

        // Deterministic replicate jitter dots
        for (vi, &v) in vals.iter().enumerate() {
            let frac = if vals.len() <= 1 {
                0.0
            } else {
                (vi as f64 / (vals.len() - 1) as f64) - 0.5
            };
            let dx = cx + frac * (bar_w * 0.6);
            let dy = y_to_px(v);
            s.push_str(&format!(
                "<circle cx=\"{dx:.1}\" cy=\"{dy:.1}\" r=\"3.4\" fill=\"{color}\" stroke=\"#ffffff\" stroke-width=\"0.9\"/>\n"
            ));
        }

        // X group label
        s.push_str(&format!(
            "<text x=\"{cx:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12\" fill=\"#0f172a\">{}</text>\n",
            mt + ph + 22.0,
            xml_esc(name)
        ));
    }

    s.push_str("</svg>");
    s
}

fn svg_dose_response_plot(
    title: &str,
    x_label: &str,
    y_label: &str,
    xs: &[f64],
    ys: &[f64],
    means: &[(f64, f64, f64)],
    fit: Option<&FourPlFit>,
) -> String {
    let (w, h) = (640.0_f64, 360.0_f64);
    let (ml, mr, mt, mb) = (66.0, 26.0, 46.0, 54.0);
    let pw = w - ml - mr;
    let ph = h - mt - mb;

    let pos_xs: Vec<f64> = xs.iter().copied().filter(|&x| x > 0.0).collect();
    let use_log = pos_xs.len() == xs.len();
    let tx = |x: f64| if use_log { x.log10() } else { x };

    let x_min = xs.iter().map(|&x| tx(x)).fold(f64::INFINITY, f64::min) - 0.25;
    let x_max = xs.iter().map(|&x| tx(x)).fold(f64::NEG_INFINITY, f64::max) + 0.25;
    let y_min = ys.iter().copied().fold(f64::INFINITY, f64::min).min(0.0);
    let y_max = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max) * 1.1;

    let x_px = |lx: f64| ml + ((lx - x_min) / (x_max - x_min).max(1e-9)) * pw;
    let y_px = |y: f64| mt + ph - ((y - y_min) / (y_max - y_min).max(1e-9)) * ph;

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" style=\"font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;\">\n"
    );
    s.push_str(&format!("<rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>\n"));
    s.push_str(&format!(
        "<text x=\"{ml}\" y=\"26\" font-size=\"15\" font-weight=\"600\" fill=\"#0f172a\">{}</text>\n",
        xml_esc(title)
    ));
    if let Some(f) = fit {
        s.push_str(&format!(
            "<text x=\"{}\" y=\"26\" text-anchor=\"end\" font-size=\"12\" fill=\"#dc2626\" font-weight=\"600\">IC50 = {:.4} · R² = {:.4}</text>\n",
            w - mr,
            f.ic50,
            f.r_squared
        ));
    }

    // Grid & ticks
    for ti in 0..=4 {
        let yv = y_min + (ti as f64 / 4.0) * (y_max - y_min);
        let py = y_px(yv);
        s.push_str(&format!(
            "<line x1=\"{ml}\" y1=\"{py:.1}\" x2=\"{}\" y2=\"{py:.1}\" stroke=\"#e2e8f0\" stroke-width=\"1\"/>\n",
            w - mr
        ));
        s.push_str(&format!(
            "<text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"11\" fill=\"#64748b\">{yv:.0}</text>\n",
            ml - 8.0,
            py + 4.0
        ));
    }
    for ti in 0..=4 {
        let xv = x_min + (ti as f64 / 4.0) * (x_max - x_min);
        let px_v = x_px(xv);
        s.push_str(&format!(
            "<line x1=\"{px_v:.1}\" y1=\"{mt}\" x2=\"{px_v:.1}\" y2=\"{}\" stroke=\"#f1f5f9\" stroke-width=\"1\"/>\n",
            mt + ph
        ));
        let lbl = if use_log {
            format!("10^{xv:.1}")
        } else {
            format!("{xv:.2}")
        };
        s.push_str(&format!(
            "<text x=\"{px_v:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\" fill=\"#64748b\">{lbl}</text>\n",
            mt + ph + 18.0
        ));
    }

    // Axes
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{mt}\" x2=\"{ml}\" y2=\"{}\" stroke=\"#334155\" stroke-width=\"1.4\"/>\n",
        mt + ph
    ));
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#334155\" stroke-width=\"1.4\"/>\n",
        mt + ph, w - mr, mt + ph
    ));
    // Axis titles
    let x_axis_title = if use_log {
        format!("log10({x_label})")
    } else {
        x_label.to_string()
    };
    s.push_str(&format!(
        "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12\" fill=\"#334155\">{}</text>\n",
        ml + pw * 0.5,
        h - 10.0,
        xml_esc(&x_axis_title)
    ));
    s.push_str(&format!(
        "<text x=\"18\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"12\" fill=\"#334155\" transform=\"rotate(-90 18 {:.1})\">{}</text>\n",
        mt + ph * 0.5,
        mt + ph * 0.5,
        xml_esc(y_label)
    ));

    // Smooth 4PL fitted curve + dashed IC50 crosshair
    if let Some(f) = fit {
        if use_log {
            let mut pts = Vec::with_capacity(120);
            for i in 0..=120 {
                let lx = x_min + (i as f64 / 120.0) * (x_max - x_min);
                let yv = four_pl_eval(lx, f.bottom, f.top, f.log10_ic50, f.hill_slope);
                pts.push(format!("{:.1},{:.1}", x_px(lx), y_px(yv)));
            }
            s.push_str(&format!(
                "<polyline fill=\"none\" stroke=\"#2563eb\" stroke-width=\"2.4\" points=\"{}\"/>\n",
                pts.join(" ")
            ));

            // IC50 dashed guide lines
            if f.log10_ic50 >= x_min && f.log10_ic50 <= x_max {
                let ix = x_px(f.log10_ic50);
                let mid_y = 0.5 * (f.bottom + f.top);
                let iy = y_px(mid_y);
                s.push_str(&format!(
                    "<line x1=\"{ix:.1}\" y1=\"{iy:.1}\" x2=\"{ix:.1}\" y2=\"{}\" stroke=\"#dc2626\" stroke-width=\"1.3\" stroke-dasharray=\"4 3\"/>\n",
                    mt + ph
                ));
                s.push_str(&format!(
                    "<line x1=\"{ml}\" y1=\"{iy:.1}\" x2=\"{ix:.1}\" y2=\"{iy:.1}\" stroke=\"#dc2626\" stroke-width=\"1.3\" stroke-dasharray=\"4 3\"/>\n"
                ));
                s.push_str(&format!(
                    "<circle cx=\"{ix:.1}\" cy=\"{iy:.1}\" r=\"4.5\" fill=\"#dc2626\" stroke=\"#ffffff\" stroke-width=\"1.2\"/>\n"
                ));
            }
        }
    }

    // Replicate scatter points (light) + concentration means ± SD (bold)
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        s.push_str(&format!(
            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"2.8\" fill=\"#94a3b8\" fill-opacity=\"0.65\"/>\n",
            x_px(tx(x)),
            y_px(y)
        ));
    }
    for &(x, ym, ysd) in means {
        let cx = x_px(tx(x));
        let cy = y_px(ym);
        if ysd > 0.0 {
            s.push_str(&format!(
                "<line x1=\"{cx:.1}\" y1=\"{:.1}\" x2=\"{cx:.1}\" y2=\"{:.1}\" stroke=\"#0f172a\" stroke-width=\"1.2\"/>\n",
                y_px(ym + ysd),
                y_px(ym - ysd)
            ));
        }
        s.push_str(&format!(
            "<circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"4.0\" fill=\"#0f172a\" stroke=\"#ffffff\" stroke-width=\"1\"/>\n"
        ));
    }

    s.push_str("</svg>");
    s
}

fn svg_km_plot(title: &str, x_label: &str, curves: &[KmCurve], badge: Option<&str>) -> String {
    let (w, h) = (640.0_f64, 360.0_f64);
    let (ml, mr, mt, mb) = (64.0, 26.0, 46.0, 52.0);
    let pw = w - ml - mr;
    let ph = h - mt - mb;

    let t_max = curves
        .iter()
        .flat_map(|c| c.times.iter().chain(c.censored_times.iter()))
        .copied()
        .fold(1.0_f64, f64::max)
        * 1.05;
    let x_px = |t: f64| ml + (t / t_max.max(1e-9)) * pw;
    let y_px = |surv: f64| mt + ph - surv.clamp(0.0, 1.0) * ph;

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" style=\"font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;\">\n"
    );
    s.push_str(&format!("<rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>\n"));
    s.push_str(&format!(
        "<text x=\"{ml}\" y=\"26\" font-size=\"15\" font-weight=\"600\" fill=\"#0f172a\">{}</text>\n",
        xml_esc(title)
    ));
    if let Some(b) = badge {
        s.push_str(&format!(
            "<text x=\"{}\" y=\"26\" text-anchor=\"end\" font-size=\"12\" fill=\"#475569\">{}</text>\n",
            w - mr,
            xml_esc(b)
        ));
    }

    // Y ticks 0..100%
    for ti in 0..=4 {
        let sv = ti as f64 * 0.25;
        let py = y_px(sv);
        s.push_str(&format!(
            "<line x1=\"{ml}\" y1=\"{py:.1}\" x2=\"{}\" y2=\"{py:.1}\" stroke=\"#e2e8f0\" stroke-width=\"1\"/>\n",
            w - mr
        ));
        s.push_str(&format!(
            "<text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"11\" fill=\"#64748b\">{:.0}%</text>\n",
            ml - 8.0,
            py + 4.0,
            sv * 100.0
        ));
    }
    // 50% median dashed reference
    let y50 = y_px(0.5);
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{y50:.1}\" x2=\"{}\" y2=\"{y50:.1}\" stroke=\"#cbd5e1\" stroke-dasharray=\"4 3\"/>\n",
        w - mr
    ));
    // X ticks
    for ti in 0..=4 {
        let tv = (ti as f64 / 4.0) * t_max;
        let px_v = x_px(tv);
        s.push_str(&format!(
            "<text x=\"{px_v:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\" fill=\"#64748b\">{tv:.0}</text>\n",
            mt + ph + 18.0
        ));
    }
    // Axes
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{mt}\" x2=\"{ml}\" y2=\"{}\" stroke=\"#334155\" stroke-width=\"1.4\"/>\n",
        mt + ph
    ));
    s.push_str(&format!(
        "<line x1=\"{ml}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#334155\" stroke-width=\"1.4\"/>\n",
        mt + ph, w - mr, mt + ph
    ));
    s.push_str(&format!(
        "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12\" fill=\"#334155\">{}</text>\n",
        ml + pw * 0.5,
        h - 10.0,
        xml_esc(x_label)
    ));

    for (ci, curve) in curves.iter().enumerate() {
        let color = PALETTE[ci % PALETTE.len()];
        let mut pts = vec![format!("{:.1},{:.1}", x_px(0.0), y_px(1.0))];
        let mut prev_s = 1.0;
        for (&t, &sv) in curve.times.iter().zip(curve.survival.iter()) {
            pts.push(format!("{:.1},{:.1}", x_px(t), y_px(prev_s)));
            pts.push(format!("{:.1},{:.1}", x_px(t), y_px(sv)));
            prev_s = sv;
        }
        if let Some(&last_c) = curve.censored_times.iter().max_by(|a, b| a.partial_cmp(b).unwrap()) {
            if last_c > curve.times.last().copied().unwrap_or(0.0) {
                pts.push(format!("{:.1},{:.1}", x_px(last_c), y_px(prev_s)));
            }
        }
        s.push_str(&format!(
            "<polyline fill=\"none\" stroke=\"{color}\" stroke-width=\"2.2\" points=\"{}\"/>\n",
            pts.join(" ")
        ));
        // Censoring + marks
        for &ct in &curve.censored_times {
            let mut surv_at_ct = 1.0;
            for (&t, &sv) in curve.times.iter().zip(curve.survival.iter()) {
                if t <= ct {
                    surv_at_ct = sv;
                }
            }
            let cx = x_px(ct);
            let cy = y_px(surv_at_ct);
            s.push_str(&format!(
                "<line x1=\"{:.1}\" y1=\"{cy:.1}\" x2=\"{:.1}\" y2=\"{cy:.1}\" stroke=\"{color}\" stroke-width=\"1.4\"/>\n",
                cx - 3.5, cx + 3.5
            ));
            s.push_str(&format!(
                "<line x1=\"{cx:.1}\" y1=\"{:.1}\" x2=\"{cx:.1}\" y2=\"{:.1}\" stroke=\"{color}\" stroke-width=\"1.4\"/>\n",
                cy - 3.5, cy + 3.5
            ));
        }

        // Legend entry (top right)
        let ly = mt + 14.0 + ci as f64 * 18.0;
        let lx = w - mr - 130.0;
        s.push_str(&format!(
            "<line x1=\"{lx:.1}\" y1=\"{ly:.1}\" x2=\"{:.1}\" y2=\"{ly:.1}\" stroke=\"{color}\" stroke-width=\"2.4\"/>\n",
            lx + 18.0
        ));
        s.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"11\" fill=\"#0f172a\">{}</text>\n",
            lx + 24.0,
            ly + 4.0,
            xml_esc(&curve.name)
        ));
    }

    s.push_str("</svg>");
    s
}

#[allow(clippy::too_many_arguments)]
fn svg_contingency_plot(
    title: &str,
    r0: &str,
    r1: &str,
    c0: &str,
    c1: &str,
    a: i64,
    b: i64,
    c: i64,
    d: i64,
    badge: Option<&str>,
) -> String {
    let (w, h) = (640.0_f64, 320.0_f64);
    let (ml, mr, mt, mb) = (110.0, 30.0, 50.0, 52.0);
    let pw = w - ml - mr;

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" style=\"font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;\">\n"
    );
    s.push_str(&format!("<rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>\n"));
    s.push_str(&format!(
        "<text x=\"24\" y=\"28\" font-size=\"15\" font-weight=\"600\" fill=\"#0f172a\">{}</text>\n",
        xml_esc(title)
    ));
    if let Some(bg) = badge {
        s.push_str(&format!(
            "<text x=\"{}\" y=\"28\" text-anchor=\"end\" font-size=\"12\" fill=\"#475569\">{}</text>\n",
            w - mr,
            xml_esc(bg)
        ));
    }

    let rows = [(r0, a, b), (r1, c, d)];
    for (ri, (label, pos, neg)) in rows.iter().enumerate() {
        let tot = (*pos + *neg).max(1) as f64;
        let p_pos = *pos as f64 / tot;
        let w_pos = pw * p_pos;
        let w_neg = pw - w_pos;
        let y = mt + 24.0 + ri as f64 * 82.0;
        let bh = 44.0;

        s.push_str(&format!(
            "<text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"13\" font-weight=\"500\" fill=\"#0f172a\">{}</text>\n",
            ml - 12.0,
            y + 27.0,
            xml_esc(label)
        ));
        s.push_str(&format!(
            "<rect x=\"{ml}\" y=\"{y:.1}\" width=\"{w_pos:.1}\" height=\"{bh}\" fill=\"#2563eb\" rx=\"3\"/>\n"
        ));
        s.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{y:.1}\" width=\"{w_neg:.1}\" height=\"{bh}\" fill=\"#cbd5e1\" rx=\"3\"/>\n",
            ml + w_pos
        ));
        if w_pos > 55.0 {
            s.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"12\" font-weight=\"600\" fill=\"#ffffff\">{pos} ({:.1}%)</text>\n",
                ml + w_pos * 0.5,
                y + 26.0,
                p_pos * 100.0
            ));
        }
        if w_neg > 55.0 {
            s.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"12\" fill=\"#334155\">{neg} ({:.1}%)</text>\n",
                ml + w_pos + w_neg * 0.5,
                y + 26.0,
                (1.0 - p_pos) * 100.0
            ));
        }
    }

    // Legend
    let ly = h - mb + 22.0;
    s.push_str(&format!(
        "<rect x=\"{ml}\" y=\"{:.1}\" width=\"14\" height=\"14\" fill=\"#2563eb\" rx=\"2\"/>\n",
        ly - 11.0
    ));
    s.push_str(&format!(
        "<text x=\"{}\" y=\"{ly:.1}\" font-size=\"12\" fill=\"#0f172a\">{}</text>\n",
        ml + 20.0,
        xml_esc(c0)
    ));
    s.push_str(&format!(
        "<rect x=\"{}\" y=\"{:.1}\" width=\"14\" height=\"14\" fill=\"#cbd5e1\" rx=\"2\"/>\n",
        ml + 170.0,
        ly - 11.0
    ));
    s.push_str(&format!(
        "<text x=\"{}\" y=\"{ly:.1}\" font-size=\"12\" fill=\"#0f172a\">{}</text>\n",
        ml + 190.0,
        xml_esc(c1)
    ));

    s.push_str("</svg>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_pl_fitter_recovers_true_ic50_within_one_percent() {
        let true_bottom: f64 = 5.0;
        let true_top: f64 = 100.0;
        let true_ic50: f64 = 0.25;
        let true_hill: f64 = -1.3;
        let doses: [f64; 10] = [0.001, 0.003, 0.01, 0.03, 0.1, 0.3, 1.0, 3.0, 10.0, 30.0];
        let ys: Vec<f64> = doses
            .iter()
            .map(|&d| four_pl_eval(d.log10(), true_bottom, true_top, true_ic50.log10(), true_hill))
            .collect();

        let fit = fit_four_pl(&doses, &ys).unwrap();
        assert!((fit.ic50 - true_ic50).abs() / true_ic50 < 0.01, "got {}", fit.ic50);
        assert!((fit.bottom - true_bottom).abs() < 0.5);
        assert!((fit.top - true_top).abs() < 0.5);
        assert!(fit.r_squared > 0.9999);
    }

    #[test]
    fn all_four_prism_study_designs_analyze_and_render_valid_svg() {
        for sheet in ExperimentSheet::starter_project() {
            let res = analyze_sheet(&sheet);
            assert!(res.error.is_none(), "error in {}: {:?}", sheet.title, res.error);
            assert!(!res.tables.is_empty());
            assert!(res.svg.starts_with("<svg") && res.svg.ends_with("</svg>"));
            assert!(!res.biolang_code.is_empty());
            assert!(!res.r_check_code.is_empty());
        }
    }

    #[test]
    fn tsv_round_trip_updates_sheet_and_recomputes() {
        let mut sheet = ExperimentSheet::sample_contingency(10);
        let tsv = sheet.to_tsv();
        assert!(tsv.contains("Treated\t24\t6"));
        sheet
            .apply_delimited("Group\tResponder\tNon-Responder\nTreated\t30\t10\nControl\t5\t35\n")
            .unwrap();
        let res = analyze_sheet(&sheet);
        assert!(res.error.is_none());
        assert!(res.r_check_code.contains("c(30, 5, 10, 35)"));
    }
}
