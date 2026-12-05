//! Pure-Rust engine for the Public Health (SPSS-style) and Wet-Lab (Prism-style)
//! Studio roles.
//!
//! Keeps all dataset loading, Variable View dictionary edits, deterministic
//! `bl-runtime` analysis execution, Output Viewer pivot tables, reproducible
//! `.bl` syntax generation, and "Check in R" script generation completely free
//! of GPUI dependencies so everything can be unit-tested headlessly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bl_core::value::{
    canonical_code_key, ColumnMeta, MeasureLevel, MissingSpec, Table, TableMeta, Value,
    ValueLabelMap,
};
use bl_runtime::epi::call_epi_builtin;
use bl_runtime::table_meta::call_table_meta_builtin;
use bl_runtime::table_ops::call_table_builtin;

/// A structured pivot table rendered inside an Output Viewer card.
#[derive(Debug, Clone)]
pub struct OutputTable {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Which detail view is active inside the Output Viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputTab {
    #[default]
    Tables,
    BioLang,
    CheckInR,
}

/// One navigable item in the Output Viewer outline.
#[derive(Debug, Clone)]
pub struct OutputItem {
    pub id: usize,
    pub title: String,
    pub subtitle: String,
    pub tables: Vec<OutputTable>,
    pub notes: Vec<String>,
    pub biolang_code: String,
    pub r_check_code: String,
    pub error: Option<String>,
}

/// Supported point-and-click analyses in Public Health (SPSS) mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisKind {
    Table1,
    Descriptives,
    TwoByTwo,
    MantelHaenszel,
    Diagnostic,
    SurveyMean,
}

impl AnalysisKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Table1 => "Table 1",
            Self::Descriptives => "Descriptives",
            Self::TwoByTwo => "2×2 OR / RR",
            Self::MantelHaenszel => "Mantel-Haenszel",
            Self::Diagnostic => "Diagnostic",
            Self::SurveyMean => "Survey Mean",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Table1 => "Stratified baseline characteristics with automatic p-values",
            Self::Descriptives => "Missing-aware numeric summary + variable codebook",
            Self::TwoByTwo => "Odds Ratio, Risk Ratio, Risk Difference, AFE, and NNT",
            Self::MantelHaenszel => "Stratified common Odds Ratio, RBG 95% CI, CMH χ², Woolf test",
            Self::Diagnostic => "Sensitivity, Specificity, PPV, NPV, LR+/LR−, Youden's J",
            Self::SurveyMean => "Design-weighted mean, Taylor SE, 95% CI, Kish n_eff, DEFF",
        }
    }
}

/// One row of the SPSS Variable View grid.
#[derive(Debug, Clone)]
pub struct VariableRow {
    pub name: String,
    pub dtype: String,
    pub measure: MeasureLevel,
    pub label: String,
    pub n_valid: usize,
    pub n_missing: usize,
    pub missing_spec: String,
    pub value_labels: String,
}

/// Active dataset loaded in the Public Health (SPSS) workspace.
#[derive(Debug, Clone)]
pub struct PublicHealthDataset {
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub load_statement: String,
    pub table: Table,
    /// SPSS "Value Labels" toggle in Data View (show `"Male"` vs raw `"1"`).
    pub show_value_labels: bool,
    /// Reproducible `.bl` dictionary transformations applied in Variable View.
    pub dictionary_steps: Vec<String>,
}

impl PublicHealthDataset {
    /// Load `.sav`, `.zsav`, `.dta`, `.csv`, or `.tsv` from disk into a
    /// `PublicHealthDataset` with its full variable dictionary intact.
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let path_escaped = path
            .to_string_lossy()
            .replace('\\', "/")
            .replace('"', "\\\"");

        let (table, reader) = match ext.as_str() {
            "sav" | "zsav" => {
                let bytes = std::fs::read(path)
                    .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
                let tbl = bl_runtime::stat_formats::parse_sav_bytes(&bytes)
                    .map_err(|e| format!("{e}"))?;
                (tbl, "read_sav")
            }
            "dta" => {
                let bytes = std::fs::read(path)
                    .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
                let tbl = bl_runtime::stat_formats::parse_dta_bytes(&bytes)
                    .map_err(|e| format!("{e}"))?;
                (tbl, "read_dta")
            }
            "tsv" | "tab" => (load_delimited_table(path, b'\t')?, "read_tsv"),
            _ => (load_delimited_table(path, b',')?, "read_csv"),
        };

        Ok(Self {
            name,
            source_path: Some(path.to_path_buf()),
            load_statement: format!("let df = {reader}(\"{path_escaped}\")"),
            table,
            show_value_labels: true,
            dictionary_steps: Vec::new(),
        })
    }

    /// Built-in 40-patient public-health cohort demonstrating coded categories
    /// (`1=Treatment, 2=Control`, `1=Male, 2=Female, 9=Refused`), declared missing
    /// codes (`999=Refused`), stratification (`Urban`/`Rural`), and survey weights.
    pub fn sample_cohort() -> Self {
        let cols = vec![
            "id".into(),
            "arm".into(),
            "sex".into(),
            "age".into(),
            "sbp".into(),
            "outcome".into(),
            "stratum".into(),
            "weight".into(),
        ];
        // Deterministic, clinically realistic 40-subject survey cohort
        let mut rows = Vec::with_capacity(40);
        for i in 0..40i64 {
            let id = i + 1;
            let arm = if i < 20 { 1 } else { 2 }; // 1=Treatment, 2=Control
            let sex = if i == 7 || i == 29 {
                9 // Refused (declared missing)
            } else if i % 2 == 0 {
                1 // Male
            } else {
                2 // Female
            };
            let age = if i == 11 {
                999 // Refused (declared missing)
            } else if arm == 1 {
                44 + (i % 15) * 2
            } else {
                46 + ((i - 20) % 14) * 2
            };
            let sbp = if i == 3 || i == 25 {
                999 // Missing measurement (declared missing)
            } else if arm == 1 {
                118 + (i % 9) * 3
            } else {
                128 + ((i - 20) % 10) * 3
            };
            let stratum = if i % 4 < 2 { 1 } else { 2 }; // 1=Urban, 2=Rural
            // Higher event rate in Control vs Treatment, differing by stratum
            let outcome = match (arm, stratum) {
                (1, 1) => i64::from(i % 5 == 0),
                (1, 2) => i64::from(i % 4 == 0),
                (2, 1) => i64::from(i % 2 == 0),
                _ => i64::from(i % 3 != 0),
            };
            let weight = if stratum == 1 { 1.25 } else { 0.85 };
            rows.push(vec![
                Value::Int(id),
                Value::Int(arm),
                Value::Int(sex),
                Value::Int(age),
                Value::Int(sbp),
                Value::Int(outcome),
                Value::Int(stratum),
                Value::Float(weight),
            ]);
        }

        let mut meta = TableMeta {
            dataset_label: Some("District Hypertension Prevention Cohort (n=40)".into()),
            columns: Default::default(),
        };
        let mut add_col = |name: &str,
                           label: &str,
                           measure: MeasureLevel,
                           vlabels: &[(&str, &str)],
                           missing: Vec<MissingSpec>| {
            let mut vl = ValueLabelMap::new();
            for &(k, v) in vlabels {
                vl.insert(k.to_string(), v.to_string());
            }
            meta.columns.insert(
                name.to_string(),
                ColumnMeta {
                    label: Some(label.to_string()),
                    value_labels: vl,
                    missing_values: missing,
                    measure: Some(measure),
                },
            );
        };
        add_col("id", "Participant ID", MeasureLevel::Nominal, &[], vec![]);
        add_col(
            "arm",
            "Intervention Arm",
            MeasureLevel::Nominal,
            &[("1", "Treatment"), ("2", "Control")],
            vec![],
        );
        add_col(
            "sex",
            "Biological Sex",
            MeasureLevel::Nominal,
            &[("1", "Male"), ("2", "Female"), ("9", "Refused")],
            vec![MissingSpec::Value(Value::Int(9))],
        );
        add_col(
            "age",
            "Age (years)",
            MeasureLevel::Scale,
            &[],
            vec![MissingSpec::Value(Value::Int(999))],
        );
        add_col(
            "sbp",
            "Systolic BP (mmHg)",
            MeasureLevel::Scale,
            &[],
            vec![MissingSpec::Range {
                low: 998.0,
                high: 999.0,
            }],
        );
        add_col(
            "outcome",
            "Hypertensive Event",
            MeasureLevel::Nominal,
            &[("0", "No Event"), ("1", "Event")],
            vec![],
        );
        add_col(
            "stratum",
            "Clinic Stratum",
            MeasureLevel::Nominal,
            &[("1", "Urban"), ("2", "Rural")],
            vec![],
        );
        add_col(
            "weight",
            "Survey Sampling Weight",
            MeasureLevel::Scale,
            &[],
            vec![],
        );

        let table = Table::new(cols, rows).with_meta(Some(Arc::new(meta)));
        let load_statement = concat!(
            "# Built-in District Hypertension Cohort (40 participants)\n",
            "# Replace with read_sav(\"survey.sav\") or read_dta(\"cohort.dta\") for your own data\n",
            "let df = from_records([\n",
            "  {id: 1, arm: 1, sex: 1, age: 44, sbp: 118, outcome: 1, stratum: 1, weight: 1.25},\n",
            "  {id: 2, arm: 1, sex: 2, age: 46, sbp: 121, outcome: 0, stratum: 1, weight: 1.25}\n",
            "])\n",
            "  |> set_var_label(\"sbp\", \"Systolic BP (mmHg)\")\n",
            "  |> set_missing(\"sbp\", 998..=999)\n",
            "  |> set_missing(\"sex\", 9)\n",
            "  |> set_value_labels(\"arm\", {\"1\": \"Treatment\", \"2\": \"Control\"})\n",
            "  |> set_value_labels(\"sex\", {\"1\": \"Male\", \"2\": \"Female\", \"9\": \"Refused\"})"
        )
        .to_string();

        Self {
            name: "sample_cohort (built-in)".into(),
            source_path: None,
            load_statement,
            table,
            show_value_labels: true,
            dictionary_steps: Vec::new(),
        }
    }

    pub fn dataset_label(&self) -> Option<&str> {
        self.table
            .meta
            .as_ref()
            .and_then(|m| m.dataset_label.as_deref())
    }

    /// Format cell `(row, col)` for Data View, respecting the SPSS Value Labels toggle
    /// and flagging user-declared missing codes visually.
    pub fn format_data_cell(&self, row_ix: usize, col_ix: usize) -> (String, bool) {
        let Some(val) = self.table.rows.get(row_ix).and_then(|r| r.get(col_ix)) else {
            return (String::new(), true);
        };
        if self.table.is_missing(col_ix, val) {
            if matches!(val, Value::Nil) {
                return ("NA".into(), true);
            }
            let suffix = self
                .table
                .value_label(col_ix, val)
                .map(|l| format!(" [{l}]"))
                .unwrap_or_else(|| " [missing]".into());
            return (format!("{val}{suffix}"), true);
        }
        if self.show_value_labels {
            if let Some(lbl) = self.table.value_label(col_ix, val) {
                return (lbl.to_string(), false);
            }
        }
        let text = match val {
            Value::Str(s) => s.clone(),
            Value::Float(f) => format!("{f:.2}"),
            other => format!("{other}"),
        };
        (text, false)
    }

    /// Build the Variable View rows summarizing every column's metadata & validity.
    pub fn variable_rows(&self) -> Vec<VariableRow> {
        let dtypes = self.table.column_types();
        self.table
            .columns
            .iter()
            .enumerate()
            .map(|(ci, name)| {
                let cm = self.table.col_meta(name);
                let measure = cm
                    .and_then(|m| m.measure)
                    .unwrap_or_else(|| match dtypes[ci] {
                        "int" | "dbl"
                            if !cm.map(|m| !m.value_labels.is_empty()).unwrap_or(false) =>
                        {
                            MeasureLevel::Scale
                        }
                        _ => MeasureLevel::Nominal,
                    });
                let mut n_valid = 0usize;
                let mut n_missing = 0usize;
                for row in self.table.rows.iter() {
                    match row.get(ci) {
                        Some(v) if !self.table.is_missing(ci, v) => n_valid += 1,
                        _ => n_missing += 1,
                    }
                }
                VariableRow {
                    name: name.clone(),
                    dtype: dtypes[ci].to_string(),
                    measure,
                    label: cm.and_then(|m| m.label.clone()).unwrap_or_default(),
                    n_valid,
                    n_missing,
                    missing_spec: cm
                        .map(|m| format_missing_specs(&m.missing_values))
                        .unwrap_or_default(),
                    value_labels: cm
                        .map(|m| format_value_labels(&m.value_labels))
                        .unwrap_or_default(),
                }
            })
            .collect()
    }

    /// Update one column's Variable View metadata in place and record reproducible
    /// BioLang syntax in `dictionary_steps`.
    pub fn apply_variable_edit(
        &mut self,
        col_name: &str,
        label: &str,
        measure: MeasureLevel,
        missing_text: &str,
        value_labels_text: &str,
    ) -> Result<(), String> {
        if self.table.col_index(col_name).is_none() {
            return Err(format!("Column '{col_name}' not found"));
        }
        let missing_specs = parse_missing_specs(missing_text)?;
        let value_labels = parse_value_labels(value_labels_text);

        let entry = self
            .table
            .meta_mut()
            .columns
            .entry(col_name.to_string())
            .or_default();
        entry.label = if label.trim().is_empty() {
            None
        } else {
            Some(label.trim().to_string())
        };
        entry.measure = Some(measure);
        entry.missing_values = missing_specs.clone();
        entry.value_labels = value_labels.clone();

        // Emit clean reproducible BioLang pipeline snippet for this variable edit
        let mut lines = Vec::new();
        if !label.trim().is_empty() {
            lines.push(format!(
                "df = df |> set_var_label({col_name:?}, {:?})",
                label.trim()
            ));
        }
        lines.push(format!(
            "df = df |> set_measure({col_name:?}, {:?})",
            measure.as_str()
        ));
        if !missing_specs.is_empty() {
            let items: Vec<String> = missing_specs
                .iter()
                .map(|s| match s {
                    MissingSpec::Value(Value::Str(t)) => format!("{t:?}"),
                    MissingSpec::Value(v) => format!("{v}"),
                    MissingSpec::Range { low, high } => {
                        format!("{{low: {low}, high: {high}}}")
                    }
                })
                .collect();
            lines.push(format!(
                "df = df |> set_missing({col_name:?}, [{}])",
                items.join(", ")
            ));
        }
        if !value_labels.is_empty() {
            let pairs: Vec<String> = value_labels
                .iter()
                .map(|(k, v)| format!("{k:?}: {v:?}"))
                .collect();
            lines.push(format!(
                "df = df |> set_value_labels({col_name:?}, {{{}}})",
                pairs.join(", ")
            ));
        }
        self.dictionary_steps.push(lines.join("\n"));
        Ok(())
    }

    /// Assemble one complete, runnable `.bl` script combining dataset loading,
    /// Variable View edits, and all Output Viewer analyses.
    pub fn full_biolang_script(&self, outputs: &[OutputItem]) -> String {
        let mut out = String::new();
        out.push_str("# Generated by BioLang Studio — Public Health Workspace\n");
        out.push_str(&self.load_statement);
        out.push('\n');
        if !self.dictionary_steps.is_empty() {
            out.push_str("\n# Variable dictionary edits\n");
            for step in &self.dictionary_steps {
                out.push_str(step);
                out.push('\n');
            }
        }
        for item in outputs {
            if !item.biolang_code.trim().is_empty() {
                out.push_str(&format!("\n# {}\n", item.title));
                out.push_str(&item.biolang_code);
                out.push('\n');
            }
        }
        out
    }
}

// ===========================================================================
// Variable dictionary text parsers/formatters
// ===========================================================================

pub fn format_missing_specs(specs: &[MissingSpec]) -> String {
    specs
        .iter()
        .map(MissingSpec::display_short)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn parse_missing_specs(text: &str) -> Result<Vec<MissingSpec>, String> {
    let mut out = Vec::new();
    for raw in text.split([',', ';']) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((a, b)) = token.split_once("..=").or_else(|| token.split_once("..")) {
            let lo: f64 = a
                .trim()
                .parse()
                .map_err(|_| format!("Invalid missing range start '{}'", a.trim()))?;
            let hi: f64 = b
                .trim()
                .parse()
                .map_err(|_| format!("Invalid missing range end '{}'", b.trim()))?;
            out.push(MissingSpec::Range {
                low: lo.min(hi),
                high: lo.max(hi),
            });
        } else if let Ok(i) = token.parse::<i64>() {
            out.push(MissingSpec::Value(Value::Int(i)));
        } else if let Ok(f) = token.parse::<f64>() {
            out.push(MissingSpec::Value(Value::Float(f)));
        } else {
            out.push(MissingSpec::Value(Value::Str(token.to_string())));
        }
    }
    Ok(out)
}

pub fn format_value_labels(map: &ValueLabelMap) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn parse_value_labels(text: &str) -> ValueLabelMap {
    let mut map = ValueLabelMap::new();
    for part in text.split([';', '\n']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

// ===========================================================================
// CSV / TSV loader into bl_core::value::Table
// ===========================================================================

fn load_delimited_table(path: &Path, delim: u8) -> Result<Table, String> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delim)
        .flexible(true)
        .from_path(path)
        .map_err(|e| format!("Cannot open '{}': {e}", path.display()))?;
    let columns: Vec<String> = reader
        .headers()
        .map_err(|e| format!("Cannot read headers: {e}"))?
        .iter()
        .map(str::to_string)
        .collect();
    let width = columns.len();
    let mut rows = Vec::new();
    for rec in reader.records().take(100_000) {
        let rec = rec.map_err(|e| format!("Malformed row: {e}"))?;
        let mut row = Vec::with_capacity(width);
        for i in 0..width {
            let cell = rec.get(i).unwrap_or("").trim();
            let val = if cell.is_empty() || matches!(cell, "NA" | "NaN" | "nan" | "null" | "NULL") {
                Value::Nil
            } else if let Ok(n) = cell.parse::<i64>() {
                Value::Int(n)
            } else if let Ok(f) = cell.parse::<f64>() {
                Value::Float(f)
            } else {
                Value::Str(cell.to_string())
            };
            row.push(val);
        }
        rows.push(row);
    }
    Ok(Table::new(columns, rows))
}

// ===========================================================================
// Deterministic BioLang analyses + "Check in R" script generators
// ===========================================================================

fn table_to_output_table(title: impl Into<String>, tbl: &Table) -> OutputTable {
    let rows = tbl
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|v| match v {
                    Value::Nil => "NA".into(),
                    Value::Str(s) => s.clone(),
                    Value::Float(f) => {
                        if f.is_finite() {
                            format!("{f:.4}")
                        } else {
                            "NaN".into()
                        }
                    }
                    other => format!("{other}"),
                })
                .collect()
        })
        .collect();
    OutputTable {
        title: title.into(),
        columns: tbl.columns.clone(),
        rows,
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

fn fmt4(x: f64) -> String {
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

/// Extract binary (true = exposed/positive/event) indicator for a cell.
/// Recognizes `1`, `true`, `"yes"`, `"event"`, `"positive"`, `"case"`, `"treatment"`,
/// or the *first* distinct non-missing level of the column.
fn binary_levels(table: &Table, col_ix: usize) -> Result<(String, String), String> {
    let mut distinct: Vec<String> = Vec::new();
    for row in table.rows.iter() {
        let Some(v) = row.get(col_ix) else {
            continue;
        };
        if table.is_missing(col_ix, v) {
            continue;
        }
        let key = canonical_code_key(v).unwrap_or_else(|| format!("{v}"));
        if !distinct.contains(&key) {
            distinct.push(key);
        }
    }
    if distinct.len() != 2 {
        return Err(format!(
            "Column '{}' has {} non-missing levels ({}); a 2×2 analysis requires exactly 2.",
            table.columns[col_ix],
            distinct.len(),
            distinct.join(", ")
        ));
    }
    distinct.sort();
    // Prefer "1" / "true" / "yes" as positive level when present
    if distinct.iter().any(|s| s == "1") && distinct.iter().any(|s| s == "0") {
        Ok(("1".into(), "0".into()))
    } else {
        Ok((distinct[0].clone(), distinct[1].clone()))
    }
}

fn label_for_key(table: &Table, col_ix: usize, key: &str) -> String {
    table
        .col_meta_at(col_ix)
        .and_then(|m| m.value_labels.get(key))
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

fn count_2x2(
    table: &Table,
    exp_ix: usize,
    out_ix: usize,
    exp_pos: &str,
    out_pos: &str,
) -> (i64, i64, i64, i64, usize) {
    let (mut a, mut b, mut c, mut d, mut excluded) = (0i64, 0i64, 0i64, 0i64, 0usize);
    for row in table.rows.iter() {
        let (Some(ev), Some(ov)) = (row.get(exp_ix), row.get(out_ix)) else {
            excluded += 1;
            continue;
        };
        if table.is_missing(exp_ix, ev) || table.is_missing(out_ix, ov) {
            excluded += 1;
            continue;
        }
        let ek = canonical_code_key(ev).unwrap_or_else(|| format!("{ev}"));
        let ok = canonical_code_key(ov).unwrap_or_else(|| format!("{ov}"));
        match (ek == exp_pos, ok == out_pos) {
            (true, true) => a += 1,
            (true, false) => b += 1,
            (false, true) => c += 1,
            (false, false) => d += 1,
        }
    }
    (a, b, c, d, excluded)
}

/// Run **Descriptives + Codebook** (`codebook(df)` & `describe(df)`).
pub fn run_descriptives(ds: &PublicHealthDataset, id: usize) -> OutputItem {
    let cb = call_table_meta_builtin("codebook", vec![Value::Table(ds.table.clone())]);
    let desc = call_table_builtin("describe", vec![Value::Table(ds.table.clone())]);
    match (cb, desc) {
        (Ok(Value::Table(cbt)), Ok(Value::Table(dt))) => {
            let total_missing: i64 = cbt
                .rows
                .iter()
                .filter_map(|r| match r.get(5) {
                    Some(Value::Int(n)) => Some(*n),
                    _ => None,
                })
                .sum();
            OutputItem {
                id,
                title: "Descriptives & Codebook".into(),
                subtitle: format!(
                    "{} · {} rows × {} cols",
                    ds.name,
                    ds.table.num_rows(),
                    ds.table.num_cols()
                ),
                tables: vec![
                    table_to_output_table("Variable Dictionary (Codebook)", &cbt),
                    table_to_output_table("Numeric Summary (excluding declared missing codes)", &dt),
                ],
                notes: vec![format!(
                    "Detected {total_missing} system or user-declared missing cell(s) excluded from means/SDs."
                )],
                biolang_code: "codebook(df)\ndescribe(df)".into(),
                r_check_code: concat!(
                    "# Check in R (using haven / base R)\n",
                    "# summary(df)\n",
                    "# sapply(df, function(x) c(n_valid = sum(!is.na(x)), n_miss = sum(is.na(x)), mean = mean(x, na.rm = TRUE), sd = sd(x, na.rm = TRUE)))\n"
                )
                .into(),
                error: None,
            }
        }
        (Err(e), _) | (_, Err(e)) => OutputItem {
            id,
            title: "Descriptives & Codebook".into(),
            subtitle: ds.name.clone(),
            tables: Vec::new(),
            notes: Vec::new(),
            biolang_code: "codebook(df)\ndescribe(df)".into(),
            r_check_code: String::new(),
            error: Some(e.to_string()),
        },
        _ => OutputItem {
            id,
            title: "Descriptives & Codebook".into(),
            subtitle: ds.name.clone(),
            tables: Vec::new(),
            notes: Vec::new(),
            biolang_code: "codebook(df)\ndescribe(df)".into(),
            r_check_code: String::new(),
            error: Some("Unexpected return type from describe/codebook".into()),
        },
    }
}

/// Run **Table 1** (`table1(df, group_col)`).
pub fn run_table1(ds: &PublicHealthDataset, group_col: &str, id: usize) -> OutputItem {
    let bl_code = format!("table1(df, {group_col:?})");
    let r_code = format!(
        concat!(
            "# Check in R (requires `tableone` package)\n",
            "library(tableone)\n",
            "# Ensure user-declared missing codes are NA before running:\n",
            "tab1 <- CreateTableOne(strata = {group_col:?}, data = df, test = TRUE)\n",
            "print(tab1, showAllLevels = TRUE)\n"
        ),
        group_col = group_col
    );
    match call_epi_builtin(
        "table1",
        vec![Value::Table(ds.table.clone()), Value::Str(group_col.into())],
    ) {
        Ok(Value::Table(t1)) => OutputItem {
            id,
            title: format!("Table 1 (by {group_col})"),
            subtitle: format!("{} · stratified by {group_col}", ds.name),
            tables: vec![table_to_output_table(
                format!("Baseline Characteristics Stratified by {group_col}"),
                &t1,
            )],
            notes: vec![
                "Continuous variables show mean ± SD (Welch t-test / one-way ANOVA p-value).".into(),
                "Nominal/ordinal or value-labeled variables show n (%) with Pearson χ² p-value.".into(),
                "System NA and user-declared missing codes (e.g. 9 / 999) are automatically excluded.".into(),
            ],
            biolang_code: bl_code,
            r_check_code: r_code,
            error: None,
        },
        Err(e) => OutputItem {
            id,
            title: format!("Table 1 (by {group_col})"),
            subtitle: ds.name.clone(),
            tables: Vec::new(),
            notes: Vec::new(),
            biolang_code: bl_code,
            r_check_code: r_code,
            error: Some(e.to_string()),
        },
        _ => OutputItem {
            id,
            title: format!("Table 1 (by {group_col})"),
            subtitle: ds.name.clone(),
            tables: Vec::new(),
            notes: Vec::new(),
            biolang_code: bl_code,
            r_check_code: r_code,
            error: Some("Unexpected return type from table1()".into()),
        },
    }
}

/// Run **2×2 Epidemiology Risk & Odds** (`odds_ratio`, `risk_ratio`, `attributable_risk`).
pub fn run_two_by_two(
    ds: &PublicHealthDataset,
    exposure_col: &str,
    outcome_col: &str,
    id: usize,
) -> OutputItem {
    let title = format!("2×2 Risk & Odds ({exposure_col} × {outcome_col})");
    let Some(exp_ix) = ds.table.col_index(exposure_col) else {
        return error_output(id, title, &ds.name, format!("Column '{exposure_col}' not found"));
    };
    let Some(out_ix) = ds.table.col_index(outcome_col) else {
        return error_output(id, title, &ds.name, format!("Column '{outcome_col}' not found"));
    };
    let (exp_pos, exp_neg) = match binary_levels(&ds.table, exp_ix) {
        Ok(pair) => pair,
        Err(msg) => return error_output(id, title, &ds.name, msg),
    };
    let (out_pos, out_neg) = match binary_levels(&ds.table, out_ix) {
        Ok(pair) => pair,
        Err(msg) => return error_output(id, title, &ds.name, msg),
    };

    let (a, b, c, d, excluded) = count_2x2(&ds.table, exp_ix, out_ix, &exp_pos, &out_pos);
    let args = vec![Value::Int(a), Value::Int(b), Value::Int(c), Value::Int(d)];
    let (or_res, rr_res, ar_res) = (
        call_epi_builtin("odds_ratio", args.clone()),
        call_epi_builtin("risk_ratio", args.clone()),
        call_epi_builtin("attributable_risk", args),
    );
    let (Ok(or_v), Ok(rr_v), Ok(ar_v)) = (or_res, rr_res, ar_res) else {
        return error_output(
            id,
            title,
            &ds.name,
            "Cannot compute 2×2 measures: one exposure group has zero observations.".into(),
        );
    };

    let exp_pos_lbl = label_for_key(&ds.table, exp_ix, &exp_pos);
    let exp_neg_lbl = label_for_key(&ds.table, exp_ix, &exp_neg);
    let out_pos_lbl = label_for_key(&ds.table, out_ix, &out_pos);
    let out_neg_lbl = label_for_key(&ds.table, out_ix, &out_neg);

    let counts_table = OutputTable {
        title: "2×2 Contingency Table".into(),
        columns: vec![
            exposure_col.into(),
            out_pos_lbl.clone(),
            out_neg_lbl.clone(),
            "Total".into(),
            "Risk".into(),
        ],
        rows: vec![
            vec![
                exp_pos_lbl.clone(),
                a.to_string(),
                b.to_string(),
                (a + b).to_string(),
                format!("{:.1}%", rec_f(&rr_v, "risk_exposed") * 100.0),
            ],
            vec![
                exp_neg_lbl.clone(),
                c.to_string(),
                d.to_string(),
                (c + d).to_string(),
                format!("{:.1}%", rec_f(&rr_v, "risk_unexposed") * 100.0),
            ],
            vec![
                "Total".into(),
                (a + c).to_string(),
                (b + d).to_string(),
                (a + b + c + d).to_string(),
                String::new(),
            ],
        ],
    };

    let measures_table = OutputTable {
        title: "Effect Measures (95% CI)".into(),
        columns: vec![
            "Measure".into(),
            "Estimate".into(),
            "95% CI Lower".into(),
            "95% CI Upper".into(),
            "p-value".into(),
        ],
        rows: vec![
            vec![
                "Odds Ratio (Wald)".into(),
                fmt4(rec_f(&or_v, "odds_ratio")),
                fmt4(rec_f(&or_v, "ci_lower")),
                fmt4(rec_f(&or_v, "ci_upper")),
                fmt_p(rec_f(&or_v, "p_value")),
            ],
            vec![
                "Risk Ratio (Katz)".into(),
                fmt4(rec_f(&rr_v, "risk_ratio")),
                fmt4(rec_f(&rr_v, "ci_lower")),
                fmt4(rec_f(&rr_v, "ci_upper")),
                fmt_p(rec_f(&rr_v, "p_value")),
            ],
            vec![
                "Risk Difference (AR)".into(),
                fmt4(rec_f(&ar_v, "risk_diff")),
                fmt4(rec_f(&ar_v, "ci_lower")),
                fmt4(rec_f(&ar_v, "ci_upper")),
                "—".into(),
            ],
            vec![
                "Attributable Fraction (AFE)".into(),
                fmt4(rec_f(&ar_v, "afe")),
                "—".into(),
                "—".into(),
                "—".into(),
            ],
            vec![
                "Number Needed to Treat (NNT)".into(),
                fmt4(rec_f(&ar_v, "nnt")),
                "—".into(),
                "—".into(),
                "—".into(),
            ],
        ],
    };

    let bl_code = format!(
        "let or_res = odds_ratio({a}, {b}, {c}, {d})\nlet rr_res = risk_ratio({a}, {b}, {c}, {d})\nlet ar_res = attributable_risk({a}, {b}, {c}, {d})\n[or_res, rr_res, ar_res]"
    );
    let r_code = format!(
        concat!(
            "# Check in R (matches BioLang odds_ratio / risk_ratio)\n",
            "library(epitools)\n",
            "# Rows: unexposed, exposed | Cols: non-event, event\n",
            "m <- matrix(c({d}, {b}, {c}, {a}), nrow = 2, byrow = FALSE)\n",
            "oddsratio.wald(m)$measure\n",
            "riskratio.wald(m)$measure\n",
            "prop.test(c({a}, {c}), c({ab}, {cd}), correct = FALSE)\n"
        ),
        a = a,
        b = b,
        c = c,
        d = d,
        ab = a + b,
        cd = c + d
    );

    OutputItem {
        id,
        title,
        subtitle: format!(
            "Exposed={exp_pos_lbl} vs {exp_neg_lbl} · Event={out_pos_lbl} (n={})",
            a + b + c + d
        ),
        tables: vec![counts_table, measures_table],
        notes: vec![
            format!("Pearson χ² = {:.4}, p = {}", rec_f(&or_v, "chi2"), fmt_p(rec_f(&or_v, "chi2_p_value"))),
            format!("Excluded {excluded} row(s) with missing exposure or outcome."),
        ],
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

/// Run **Mantel-Haenszel** stratified common Odds Ratio (`mantel_haenszel`).
pub fn run_mantel_haenszel(
    ds: &PublicHealthDataset,
    exposure_col: &str,
    outcome_col: &str,
    stratum_col: &str,
    id: usize,
) -> OutputItem {
    let title = format!("Mantel-Haenszel ({exposure_col} × {outcome_col} | {stratum_col})");
    let (Some(exp_ix), Some(out_ix), Some(st_ix)) = (
        ds.table.col_index(exposure_col),
        ds.table.col_index(outcome_col),
        ds.table.col_index(stratum_col),
    ) else {
        return error_output(id, title, &ds.name, "Selected column not found.".into());
    };
    let (exp_pos, _) = match binary_levels(&ds.table, exp_ix) {
        Ok(p) => p,
        Err(msg) => return error_output(id, title, &ds.name, msg),
    };
    let (out_pos, _) = match binary_levels(&ds.table, out_ix) {
        Ok(p) => p,
        Err(msg) => return error_output(id, title, &ds.name, msg),
    };

    let mut strata_counts: BTreeMap<String, (i64, i64, i64, i64)> = BTreeMap::new();
    let mut excluded = 0usize;
    for row in ds.table.rows.iter() {
        let (Some(ev), Some(ov), Some(sv)) = (row.get(exp_ix), row.get(out_ix), row.get(st_ix)) else {
            excluded += 1;
            continue;
        };
        if ds.table.is_missing(exp_ix, ev)
            || ds.table.is_missing(out_ix, ov)
            || ds.table.is_missing(st_ix, sv)
        {
            excluded += 1;
            continue;
        }
        let s_key = canonical_code_key(sv).unwrap_or_else(|| format!("{sv}"));
        let s_lbl = label_for_key(&ds.table, st_ix, &s_key);
        let entry = strata_counts.entry(s_lbl).or_insert((0, 0, 0, 0));
        let ek = canonical_code_key(ev).unwrap_or_else(|| format!("{ev}"));
        let ok = canonical_code_key(ov).unwrap_or_else(|| format!("{ov}"));
        match (ek == exp_pos, ok == out_pos) {
            (true, true) => entry.0 += 1,
            (true, false) => entry.1 += 1,
            (false, true) => entry.2 += 1,
            (false, false) => entry.3 += 1,
        }
    }

    let strata_list: Vec<Value> = strata_counts
        .values()
        .map(|&(a, b, c, d)| {
            Value::List(vec![Value::Int(a), Value::Int(b), Value::Int(c), Value::Int(d)].into())
        })
        .collect();

    let res = match call_epi_builtin("mantel_haenszel", vec![Value::List(strata_list.into())]) {
        Ok(v) => v,
        Err(e) => return error_output(id, title, &ds.name, e.to_string()),
    };

    let strata_table = OutputTable {
        title: format!("Stratum-Specific 2×2 Tables ({stratum_col})"),
        columns: vec![
            stratum_col.into(),
            "a (Exp+, Out+)".into(),
            "b (Exp+, Out-)".into(),
            "c (Exp-, Out+)".into(),
            "d (Exp-, Out-)".into(),
        ],
        rows: strata_counts
            .iter()
            .map(|(s, &(a, b, c, d))| {
                vec![s.clone(), a.to_string(), b.to_string(), c.to_string(), d.to_string()]
            })
            .collect(),
    };

    let summary_table = OutputTable {
        title: "Cochran-Mantel-Haenszel Summary".into(),
        columns: vec!["Metric".into(), "Value".into()],
        rows: vec![
            vec!["Common Odds Ratio (MH OR)".into(), fmt4(rec_f(&res, "mh_or"))],
            vec![
                "95% CI (Robins-Breslow-Greenland)".into(),
                format!("({}, {})", fmt4(rec_f(&res, "ci_lower")), fmt4(rec_f(&res, "ci_upper"))),
            ],
            vec!["CMH χ² (continuity-corrected)".into(), fmt4(rec_f(&res, "cmh_chi2"))],
            vec!["CMH p-value".into(), fmt_p(rec_f(&res, "p_value"))],
            vec!["Woolf Homogeneity χ²".into(), fmt4(rec_f(&res, "woolf_chi2"))],
            vec!["Woolf Homogeneity p-value".into(), fmt_p(rec_f(&res, "woolf_p_value"))],
        ],
    };

    let bl_strata: Vec<String> = strata_counts
        .values()
        .map(|&(a, b, c, d)| format!("[{a}, {b}, {c}, {d}]"))
        .collect();
    let bl_code = format!("mantel_haenszel([{}])", bl_strata.join(", "));
    let r_cells: Vec<String> = strata_counts
        .values()
        .map(|&(a, b, c, d)| format!("{a}, {c}, {b}, {d}"))
        .collect();
    let r_code = format!(
        concat!(
            "# Check in R (base stats::mantelhaen.test)\n",
            "arr <- array(c({cells}), dim = c(2, 2, {k}))\n",
            "mantelhaen.test(arr)\n"
        ),
        cells = r_cells.join(", "),
        k = strata_counts.len()
    );

    OutputItem {
        id,
        title,
        subtitle: format!("{} strata · excluded {excluded} missing row(s)", strata_counts.len()),
        tables: vec![strata_table, summary_table],
        notes: vec![
            "Woolf p < 0.05 suggests effect modification across strata (heterogeneous ORs).".into(),
        ],
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

/// Run **Diagnostic Test Accuracy** (`diagnostic_accuracy(tp, fp, fn, tn)`).
pub fn run_diagnostic(
    ds: &PublicHealthDataset,
    test_col: &str,
    gold_col: &str,
    id: usize,
) -> OutputItem {
    let title = format!("Diagnostic Accuracy ({test_col} vs {gold_col})");
    let (Some(t_ix), Some(g_ix)) = (ds.table.col_index(test_col), ds.table.col_index(gold_col)) else {
        return error_output(id, title, &ds.name, "Selected column not found.".into());
    };
    let (t_pos, _) = match binary_levels(&ds.table, t_ix) {
        Ok(p) => p,
        Err(msg) => return error_output(id, title, &ds.name, msg),
    };
    let (g_pos, _) = match binary_levels(&ds.table, g_ix) {
        Ok(p) => p,
        Err(msg) => return error_output(id, title, &ds.name, msg),
    };

    // test=pos & gold=pos -> TP; test=pos & gold=neg -> FP; test=neg & gold=pos -> FN; test=neg & gold=neg -> TN
    let (tp, fp, fn_c, tn, excluded) = count_2x2(&ds.table, t_ix, g_ix, &t_pos, &g_pos);
    let res = match call_epi_builtin(
        "diagnostic_accuracy",
        vec![Value::Int(tp), Value::Int(fp), Value::Int(fn_c), Value::Int(tn)],
    ) {
        Ok(v) => v,
        Err(e) => return error_output(id, title, &ds.name, e.to_string()),
    };

    let metrics = OutputTable {
        title: "Diagnostic Test Performance (Wilson 95% CI)".into(),
        columns: vec!["Metric".into(), "Estimate".into(), "95% CI".into()],
        rows: vec![
            vec![
                "Sensitivity".into(),
                fmt4(rec_f(&res, "sensitivity")),
                format!("({}, {})", fmt4(rec_f(&res, "sensitivity_ci_lower")), fmt4(rec_f(&res, "sensitivity_ci_upper"))),
            ],
            vec![
                "Specificity".into(),
                fmt4(rec_f(&res, "specificity")),
                format!("({}, {})", fmt4(rec_f(&res, "specificity_ci_lower")), fmt4(rec_f(&res, "specificity_ci_upper"))),
            ],
            vec!["PPV (Precision)".into(), fmt4(rec_f(&res, "ppv")), "—".into()],
            vec!["NPV".into(), fmt4(rec_f(&res, "npv")), "—".into()],
            vec!["Likelihood Ratio + (LR+)".into(), fmt4(rec_f(&res, "lr_pos")), "—".into()],
            vec!["Likelihood Ratio − (LR−)".into(), fmt4(rec_f(&res, "lr_neg")), "—".into()],
            vec!["Accuracy".into(), fmt4(rec_f(&res, "accuracy")), "—".into()],
            vec!["Youden's J".into(), fmt4(rec_f(&res, "youden_j")), "—".into()],
            vec!["F1 Score".into(), fmt4(rec_f(&res, "f1")), "—".into()],
        ],
    };

    let bl_code = format!("diagnostic_accuracy({tp}, {fp}, {fn_c}, {tn})");
    let r_code = format!(
        concat!(
            "# Check in R (using epiR or base prop.test)\n",
            "prop.test({tp}, {tp_fn}, correct = FALSE) # Sensitivity (Wilson CI)\n",
            "prop.test({tn}, {tn_fp}, correct = FALSE) # Specificity (Wilson CI)\n",
            "# library(epiR); epi.tests(c({tp}, {fp}, {fn_c}, {tn}))\n"
        ),
        tp = tp,
        fp = fp,
        fn_c = fn_c,
        tn = tn,
        tp_fn = tp + fn_c,
        tn_fp = tn + fp
    );

    OutputItem {
        id,
        title,
        subtitle: format!("TP={tp}, FP={fp}, FN={fn_c}, TN={tn} (excluded {excluded} missing)"),
        tables: vec![metrics],
        notes: vec![format!("Observed prevalence = {:.1}%", rec_f(&res, "prevalence") * 100.0)],
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

/// Run **Survey Weighted Mean** (`survey_mean(values, weights)`).
pub fn run_survey_mean(
    ds: &PublicHealthDataset,
    value_col: &str,
    weight_col: &str,
    id: usize,
) -> OutputItem {
    let title = format!("Survey Weighted Mean ({value_col}, w={weight_col})");
    let (Some(v_ix), Some(w_ix)) = (ds.table.col_index(value_col), ds.table.col_index(weight_col))
    else {
        return error_output(id, title, &ds.name, "Selected column not found.".into());
    };

    let mut vals = Vec::new();
    let mut weights = Vec::new();
    let mut excluded = 0usize;
    for row in ds.table.rows.iter() {
        let (Some(vv), Some(wv)) = (row.get(v_ix), row.get(w_ix)) else {
            excluded += 1;
            continue;
        };
        if ds.table.is_missing(v_ix, vv) || ds.table.is_missing(w_ix, wv) {
            excluded += 1;
            continue;
        }
        let vx = match vv {
            Value::Int(n) => Some(*n as f64),
            Value::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        };
        let wx = match wv {
            Value::Int(n) => Some(*n as f64),
            Value::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        };
        match (vx, wx) {
            (Some(v), Some(w)) if w >= 0.0 => {
                vals.push(Value::Float(v));
                weights.push(Value::Float(w));
            }
            _ => excluded += 1,
        }
    }

    let n_valid = vals.len();
    let res = match call_epi_builtin(
        "survey_mean",
        vec![Value::List(vals.into()), Value::List(weights.into())],
    ) {
        Ok(v) => v,
        Err(e) => return error_output(id, title, &ds.name, e.to_string()),
    };

    let tbl = OutputTable {
        title: "Design-Weighted Estimate".into(),
        columns: vec!["Metric".into(), "Value".into()],
        rows: vec![
            vec!["Weighted Mean".into(), fmt4(rec_f(&res, "mean"))],
            vec!["Taylor-Linearized SE".into(), fmt4(rec_f(&res, "se"))],
            vec![
                "95% CI".into(),
                format!("({}, {})", fmt4(rec_f(&res, "ci_lower")), fmt4(rec_f(&res, "ci_upper"))),
            ],
            vec!["Valid Observations (n)".into(), n_valid.to_string()],
            vec!["Kish Effective Sample Size (n_eff)".into(), fmt4(rec_f(&res, "n_effective"))],
            vec!["Design Effect (DEFF)".into(), fmt4(rec_f(&res, "deff"))],
        ],
    };

    let bl_code = format!(
        "let clean = df |> apply_missing() |> drop_null({value_col:?}) |> drop_null({weight_col:?})\nsurvey_mean(col_values(clean, {value_col:?}), col_values(clean, {weight_col:?}))"
    );
    let r_code = format!(
        concat!(
            "# Check in R (using `survey` package)\n",
            "library(survey)\n",
            "des <- svydesign(ids = ~1, weights = ~{weight_col}, data = df)\n",
            "est <- svymean(~{value_col}, des, na.rm = TRUE)\n",
            "print(est); confint(est)\n"
        ),
        value_col = value_col,
        weight_col = weight_col
    );

    OutputItem {
        id,
        title,
        subtitle: format!("n={n_valid} valid · excluded {excluded} missing/invalid row(s)"),
        tables: vec![tbl],
        notes: vec![
            "Automatically excludes system NA and user-declared missing codes before weighting.".into(),
        ],
        biolang_code: bl_code,
        r_check_code: r_code,
        error: None,
    }
}

fn error_output(id: usize, title: String, ds_name: &str, msg: String) -> OutputItem {
    OutputItem {
        id,
        title,
        subtitle: ds_name.to_string(),
        tables: Vec::new(),
        notes: Vec::new(),
        biolang_code: String::new(),
        r_check_code: String::new(),
        error: Some(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_cohort_runs_all_public_health_analyses_and_excludes_missing_codes() {
        let mut ds = PublicHealthDataset::sample_cohort();
        assert_eq!(ds.table.num_rows(), 40);

        // 1. Variable View reports declared missing codes & value labels
        let vrows = ds.variable_rows();
        let sbp_row = vrows.iter().find(|r| r.name == "sbp").unwrap();
        assert_eq!(sbp_row.measure, MeasureLevel::Scale);
        assert_eq!(sbp_row.n_valid, 38);
        assert_eq!(sbp_row.n_missing, 2); // two 999s excluded!
        assert!(sbp_row.missing_spec.contains("998..999"));

        // 2. Descriptives & Table 1 succeed cleanly
        let desc = run_descriptives(&ds, 1);
        assert!(desc.error.is_none());
        assert_eq!(desc.tables.len(), 2);

        let t1 = run_table1(&ds, "arm", 2);
        assert!(t1.error.is_none());
        assert_eq!(
            t1.tables[0].columns,
            vec!["Variable", "Overall", "Control", "Treatment", "p_value"]
        );
        assert!(t1.r_check_code.contains("CreateTableOne"));

        // 3. 2x2 OR/RR/AR, Mantel-Haenszel, Diagnostic, Survey Mean
        let r2x2 = run_two_by_two(&ds, "arm", "outcome", 3);
        assert!(r2x2.error.is_none());
        assert_eq!(r2x2.tables.len(), 2);
        assert!(r2x2.r_check_code.contains("oddsratio.wald"));

        let mh = run_mantel_haenszel(&ds, "arm", "outcome", "stratum", 4);
        assert!(mh.error.is_none());
        assert!(mh.r_check_code.contains("mantelhaen.test"));

        let dx = run_diagnostic(&ds, "arm", "outcome", 5);
        assert!(dx.error.is_none());
        assert!(dx.r_check_code.contains("prop.test"));

        let sm = run_survey_mean(&ds, "sbp", "weight", 6);
        assert!(sm.error.is_none());
        assert!(sm.r_check_code.contains("svymean"));

        // 4. Editing Variable View updates TableMeta & logs .bl syntax
        ds.apply_variable_edit(
            "age",
            "Participant Age (yrs)",
            MeasureLevel::Scale,
            "999, -9",
            "",
        )
        .unwrap();
        assert_eq!(
            ds.table.col_meta("age").unwrap().label.as_deref(),
            Some("Participant Age (yrs)")
        );
        let script = ds.full_biolang_script(&[t1, r2x2]);
        assert!(script.contains("set_var_label(\"age\", \"Participant Age (yrs)\")"));
        assert!(script.contains("table1(df, \"arm\")"));
    }

    #[test]
    fn missing_spec_and_value_label_parsers_round_trip() {
        let specs = parse_missing_specs("9, 98..99, Refused").unwrap();
        assert_eq!(specs.len(), 3);
        assert!(specs[1].matches(&Value::Int(98)));
        assert!(specs[1].matches(&Value::Int(99)));
        assert!(!specs[1].matches(&Value::Int(97)));

        let vl = parse_value_labels("1=Male; 2=Female; 9=Refused");
        assert_eq!(vl.get("1").map(String::as_str), Some("Male"));
        assert_eq!(vl.get("9").map(String::as_str), Some("Refused"));
        assert_eq!(format_value_labels(&vl), "1=Male; 2=Female; 9=Refused");
    }
}
