//! A table as the grid shows it: text cells with a type per column.
//!
//! Session results and viewed files both become this, so one grid draws both.
//! Filtering supports plain substring search as well as biologist-friendly
//! structured clauses combined with spaces (AND):
//!
//! - `chrom=chr17` / `chrom==chr17` / `chrom!=chrM`
//! - `padj<0.05` / `length>=50000` / `qual>30`
//! - `gene~BRCA` / `info!~benign` / `chrom:chr17`
//! - `score=NA` / `score!=NA` (missing-value filter)
//! - `chr17:7661779-7687538` (genomic region overlap when coordinate columns exist)

pub struct TableView {
    pub columns: Vec<String>,
    pub types: Vec<&'static str>,
    pub rows: Vec<Vec<String>>,
    /// Rows in the source table, which can exceed `rows.len()`.
    pub total_rows: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    Ascending,
    Descending,
}

/// Whether `cell` represents a missing value in bio/tabular conventions.
pub fn is_missing(cell: &str) -> bool {
    matches!(
        cell.trim(),
        "" | "." | "NA" | "NaN" | "nan" | "null" | "NULL" | "nil"
    )
}

#[derive(Debug, Clone, PartialEq)]
enum Clause {
    /// Any cell contains `needle` (already lowercased).
    AnyContains(String),
    /// A specific column satisfies `op` against `rhs`.
    Column {
        col: usize,
        op: Op,
        rhs: String,
        rhs_lower: String,
        rhs_num: Option<f64>,
    },
    /// Genomic region overlap (`chrom:start-end`, 1-based inclusive).
    Region {
        chrom_col: usize,
        start_col: usize,
        end_col: Option<usize>,
        chrom_lower: String,
        start: i64,
        end: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    NotContains,
}

/// The rows of `view` to show, as indices into `view.rows`: those matching
/// `filter` (blank keeps every row), ordered by the `sort` column if there is
/// one and otherwise left in file order.
///
/// Number columns sort as numbers. Cells that are not numbers there (missing
/// values) go last in either direction, so they never sit on top of the data.
pub fn arrange(view: &TableView, filter: &str, sort: Option<(usize, Direction)>) -> Vec<usize> {
    let clauses = parse_filter(view, filter);
    let mut rows: Vec<usize> = (0..view.rows.len())
        .filter(|&index| matches_all(view, &view.rows[index], &clauses))
        .collect();

    let Some((column, direction)) = sort else {
        return rows;
    };
    let cell = |index: usize| view.rows[index].get(column).map(String::as_str).unwrap_or("");
    let directed = |ordering: std::cmp::Ordering| match direction {
        Direction::Ascending => ordering,
        Direction::Descending => ordering.reverse(),
    };
    let numeric = matches!(view.types.get(column).copied(), Some("int" | "dbl"));
    if numeric {
        let number = |index: usize| cell(index).parse::<f64>().ok().filter(|value| !value.is_nan());
        // The sort is stable, so equal values keep file order.
        rows.sort_by(|&left, &right| match (number(left), number(right)) {
            (Some(left), Some(right)) => directed(left.total_cmp(&right)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
    } else {
        rows.sort_by(|&left, &right| directed(cell(left).cmp(cell(right))));
    }
    rows
}

fn parse_filter(view: &TableView, query: &str) -> Vec<Clause> {
    let tokens = split_tokens(query);
    if tokens.is_empty() {
        return Vec::new();
    }
    // If there are no recognized structured clauses at all and the whole query
    // contains spaces (like "nothing like this"), check whether any individual
    // token is a structured clause; if none are, treat the trimmed query as a
    // single substring search so multi-word cell text still matches intuitively.
    let parsed: Vec<(Clause, bool)> = tokens
        .iter()
        .map(|token| parse_token(view, token))
        .collect();
    if parsed.iter().all(|(_, structured)| !structured) && tokens.len() > 1 {
        return vec![Clause::AnyContains(query.trim().to_lowercase())];
    }
    parsed.into_iter().map(|(clause, _)| clause).collect()
}

/// Split `query` on whitespace, keeping quoted substrings together.
fn split_tokens(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<char> = None;

    for ch in query.chars() {
        match in_quote {
            Some(q) if ch == q => in_quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Parse one token, returning `(clause, was_structured)`.
fn parse_token(view: &TableView, token: &str) -> (Clause, bool) {
    // 1. Genomic region shorthand `chrom:start-end` (when the table has
    //    genomic coordinate columns).
    if let Some(region) = try_parse_region(view, token) {
        return (region, true);
    }

    // 2. Column comparison operators, longest operator first.
    const OPS: [(&str, Op); 9] = [
        (">=", Op::Ge),
        ("<=", Op::Le),
        ("!=", Op::Ne),
        ("==", Op::Eq),
        ("!~", Op::NotContains),
        (">", Op::Gt),
        ("<", Op::Lt),
        ("=", Op::Eq),
        ("~", Op::Contains),
    ];

    for (symbol, op) in OPS {
        if let Some((lhs, rhs)) = token.split_once(symbol) {
            if !lhs.is_empty() && !rhs.is_empty() {
                if let Some(col) = find_column(view, lhs) {
                    let rhs_str = rhs.to_string();
                    let rhs_lower = rhs.to_lowercase();
                    let rhs_num = rhs.parse::<f64>().ok().filter(|v| v.is_finite());
                    return (
                        Clause::Column {
                            col,
                            op,
                            rhs: rhs_str,
                            rhs_lower,
                            rhs_num,
                        },
                        true,
                    );
                }
            }
        }
    }

    // 3. `col:value` shorthand — only when `col` actually names a column in
    //    this table, so literals like `GO:0006915` or SAM tags `NM:i:0` stay
    //    plain substring searches.
    if let Some((lhs, rhs)) = token.split_once(':') {
        if !lhs.is_empty() && !rhs.is_empty() {
            if let Some(col) = find_column(view, lhs) {
                return (
                    Clause::Column {
                        col,
                        op: Op::Contains,
                        rhs: rhs.to_string(),
                        rhs_lower: rhs.to_lowercase(),
                        rhs_num: None,
                    },
                    true,
                );
            }
        }
    }

    (Clause::AnyContains(token.to_lowercase()), false)
}

fn find_column(view: &TableView, name: &str) -> Option<usize> {
    view.columns
        .iter()
        .position(|col| col.eq_ignore_ascii_case(name))
}

fn try_parse_region(view: &TableView, token: &str) -> Option<Clause> {
    let (chrom, range) = token.split_once(':')?;
    let (start_s, end_s) = range.split_once('-')?;
    if chrom.is_empty() || start_s.is_empty() || end_s.is_empty() {
        return None;
    }
    let start: i64 = start_s.replace(',', "").parse().ok()?;
    let end: i64 = end_s.replace(',', "").parse().ok()?;
    if start > end {
        return None;
    }

    let chrom_col = ["chrom", "chr", "seqid", "rname", "chromosome"]
        .iter()
        .find_map(|name| find_column(view, name))?;
    let start_col = ["start", "pos", "position", "start_position"]
        .iter()
        .find_map(|name| find_column(view, name))?;
    let end_col = ["end", "stop", "end_position"]
        .iter()
        .find_map(|name| find_column(view, name));

    Some(Clause::Region {
        chrom_col,
        start_col,
        end_col,
        chrom_lower: chrom.to_lowercase(),
        start,
        end,
    })
}

fn matches_all(view: &TableView, row: &[String], clauses: &[Clause]) -> bool {
    clauses.iter().all(|clause| matches_clause(view, row, clause))
}

fn matches_clause(view: &TableView, row: &[String], clause: &Clause) -> bool {
    match clause {
        Clause::AnyContains(needle) => row
            .iter()
            .any(|cell| cell.to_lowercase().contains(needle.as_str())),
        Clause::Column {
            col,
            op,
            rhs,
            rhs_lower,
            rhs_num,
        } => {
            let cell = row.get(*col).map(String::as_str).unwrap_or("");
            // Special handling for `col=NA` / `col!=NA` / `col=missing`.
            if matches!(rhs_lower.as_str(), "na" | "missing" | "null" | "nil")
                && matches!(op, Op::Eq | Op::Ne)
            {
                let miss = is_missing(cell);
                return if *op == Op::Eq { miss } else { !miss };
            }

            let is_numeric_col = matches!(view.types.get(*col).copied(), Some("int" | "dbl"));
            match op {
                Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                    let (Some(lhs_n), Some(rhs_n)) = (
                        cell.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
                        *rhs_num,
                    ) else {
                        return false;
                    };
                    match op {
                        Op::Lt => lhs_n < rhs_n,
                        Op::Le => lhs_n <= rhs_n,
                        Op::Gt => lhs_n > rhs_n,
                        Op::Ge => lhs_n >= rhs_n,
                        _ => unreachable!(),
                    }
                }
                Op::Eq | Op::Ne => {
                    let eq = if is_numeric_col {
                        match (
                            cell.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
                            *rhs_num,
                        ) {
                            (Some(a), Some(b)) => a == b,
                            _ => cell.eq_ignore_ascii_case(rhs),
                        }
                    } else {
                        cell.eq_ignore_ascii_case(rhs)
                    };
                    if *op == Op::Eq { eq } else { !eq }
                }
                Op::Contains => cell.to_lowercase().contains(rhs_lower.as_str()),
                Op::NotContains => !cell.to_lowercase().contains(rhs_lower.as_str()),
            }
        }
        Clause::Region {
            chrom_col,
            start_col,
            end_col,
            chrom_lower,
            start,
            end,
        } => {
            let row_chrom = row
                .get(*chrom_col)
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            if row_chrom != *chrom_lower {
                return false;
            }
            let Some(row_start) = row
                .get(*start_col)
                .and_then(|s| s.trim().parse::<i64>().ok())
            else {
                return false;
            };
            let row_end = end_col
                .and_then(|col| row.get(col))
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(row_start);
            row_end >= *start && row_start <= *end
        }
    }
}

/// Write the rows of `view` selected by `order` (respecting the current filter
/// and sort) to `path` as CSV or TSV (inferred from `.tsv`/`.tab` extension).
pub fn export_delimited(view: &TableView, order: &[usize], path: &std::path::Path) -> Result<(), String> {
    let delimiter = if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tsv") || e.eq_ignore_ascii_case("tab"))
    {
        b'\t'
    } else {
        b','
    };
    let mut writer = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .from_path(path)
        .map_err(|e| e.to_string())?;
    writer.write_record(&view.columns).map_err(|e| e.to_string())?;
    for &row_ix in order {
        if let Some(row) = view.rows.get(row_ix) {
            writer.write_record(row).map_err(|e| e.to_string())?;
        }
    }
    writer.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TableView {
        let rows = [
            ["TP53", "chr17", "19149"],
            ["BRCA1", "chr17", "81189"],
            ["EGFR", "chr7", "NA"],
            ["MYC", "chr8", "6001"],
        ];
        TableView {
            columns: vec!["gene".into(), "chrom".into(), "length".into()],
            types: vec!["str", "str", "int"],
            rows: rows
                .iter()
                .map(|row| row.iter().map(|cell| cell.to_string()).collect())
                .collect(),
            total_rows: rows.len(),
        }
    }

    #[test]
    fn no_filter_and_no_sort_keeps_file_order() {
        assert_eq!(arrange(&sample(), "  ", None), [0, 1, 2, 3]);
    }

    #[test]
    fn filter_matches_any_cell_ignoring_case() {
        assert_eq!(arrange(&sample(), "CHR17", None), [0, 1]);
        assert_eq!(arrange(&sample(), "egf", None), [2]);
        assert!(arrange(&sample(), "nothing like this", None).is_empty());
    }

    #[test]
    fn structured_column_filters_combine_with_and() {
        let view = sample();
        assert_eq!(arrange(&view, "chrom=chr17 length>50000", None), [1]);
        assert_eq!(arrange(&view, "chrom!=chr17 length>=6001", None), [3]);
        assert_eq!(arrange(&view, "length=NA", None), [2]);
        assert_eq!(arrange(&view, "length!=NA chrom=chr17", None), [0, 1]);
        assert_eq!(arrange(&view, "gene~brc", None), [1]);
        assert_eq!(arrange(&view, "gene!~p53 chrom:chr17", None), [1]);
    }

    #[test]
    fn unknown_colon_terms_like_go_ids_fall_back_to_substring_search() {
        let view = TableView {
            columns: vec!["gene".into(), "tags".into()],
            types: vec!["str", "str"],
            rows: vec![
                vec!["TP53".into(), "GO:0006915 NM:i:0".into()],
                vec!["MYC".into(), "GO:0008283 NM:i:2".into()],
            ],
            total_rows: 2,
        };
        assert_eq!(arrange(&view, "GO:0006915", None), [0]);
        assert_eq!(arrange(&view, "NM:i:2", None), [1]);
    }

    #[test]
    fn genomic_region_filter_matches_bed_and_vcf_coordinates() {
        let bed = TableView {
            columns: vec!["chrom".into(), "start".into(), "end".into(), "name".into()],
            types: vec!["str", "int", "int", "str"],
            rows: vec![
                vec!["chr17".into(), "100".into(), "200".into(), "p1".into()],
                vec!["chr17".into(), "500".into(), "900".into(), "p2".into()],
                vec!["chr1".into(), "500".into(), "900".into(), "p3".into()],
            ],
            total_rows: 3,
        };
        assert_eq!(arrange(&bed, "chr17:400-600", None), [1]);
        assert_eq!(arrange(&bed, "chr17:150-550", None), [0, 1]);

        let vcf = TableView {
            columns: vec!["CHROM".into(), "POS".into(), "QUAL".into()],
            types: vec!["str", "int", "dbl"],
            rows: vec![
                vec!["chr17".into(), "7675088".into(), "95.2".into()],
                vec!["chr17".into(), "7675090".into(), "12.0".into()],
            ],
            total_rows: 2,
        };
        assert_eq!(arrange(&vcf, "chr17:7,675,000-7,676,000 qual>=50", None), [0]);
    }

    #[test]
    fn numbers_sort_as_numbers_with_missing_values_last() {
        // As text, "6001" would sort after "19149".
        assert_eq!(
            arrange(&sample(), "", Some((2, Direction::Ascending))),
            [3, 0, 1, 2]
        );
        assert_eq!(
            arrange(&sample(), "", Some((2, Direction::Descending))),
            [1, 0, 3, 2]
        );
    }

    #[test]
    fn text_sorts_as_text_and_combines_with_a_filter() {
        assert_eq!(
            arrange(&sample(), "", Some((0, Direction::Ascending))),
            [1, 2, 3, 0]
        );
        assert_eq!(
            arrange(&sample(), "chr17", Some((0, Direction::Descending))),
            [0, 1]
        );
    }

    #[test]
    fn exports_filtered_and_sorted_rows_to_csv_and_tsv() {
        let dir = std::env::temp_dir().join(format!("biolang-studio-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let view = sample();
        let order = arrange(&view, "chrom=chr17", Some((2, Direction::Descending)));

        let csv_path = dir.join("filtered.csv");
        export_delimited(&view, &order, &csv_path).unwrap();
        let csv_text = std::fs::read_to_string(&csv_path).unwrap();
        assert_eq!(
            csv_text.lines().collect::<Vec<_>>(),
            ["gene,chrom,length", "BRCA1,chr17,81189", "TP53,chr17,19149"]
        );

        let tsv_path = dir.join("filtered.tsv");
        export_delimited(&view, &order, &tsv_path).unwrap();
        let tsv_text = std::fs::read_to_string(&tsv_path).unwrap();
        assert_eq!(
            tsv_text.lines().collect::<Vec<_>>(),
            ["gene\tchrom\tlength", "BRCA1\tchr17\t81189", "TP53\tchr17\t19149"]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
