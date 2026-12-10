//! Pure-Rust GraphPad Prism `.pzfx` XML importer.
//!
//! Parses `<GraphPadPrismFile>` XML tables (`OneWay`, `XY`, `Survival`, `Contingency`),
//! preserving table titles, column/subcolumn structure, and skipping cells marked
//! `Excluded="1"`. Zero GPL code — clean-room XML reader using `roxmltree`.

use crate::engine::{ExperimentSheet, StudyDesign};

/// Parse a GraphPad Prism `.pzfx` XML document into one or more [`ExperimentSheet`]s.
pub fn parse_pzfx(xml: &str, start_id: usize) -> Result<Vec<ExperimentSheet>, String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| format!("Invalid Prism .pzfx XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "GraphPadPrismFile" {
        return Err(format!(
            "Not a GraphPad Prism .pzfx file (root element <{}>)",
            root.tag_name().name()
        ));
    }

    let mut sheets = Vec::new();
    let mut next_id = start_id;

    for node in root.children().filter(|n| n.is_element() && n.tag_name().name() == "Table") {
        let table_type = node.attribute("TableType").unwrap_or("OneWay");
        let design = match table_type {
            "XY" => StudyDesign::DoseResponseXY,
            "Survival" => StudyDesign::Survival,
            "Contingency" => StudyDesign::Contingency,
            _ => StudyDesign::Column,
        };

        let title = child_text(node, "Title")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Imported Table {next_id}"));

        let mut columns: Vec<String> = Vec::new();
        let mut col_data: Vec<Vec<Option<f64>>> = Vec::new();

        // Optional <XColumn> (XY and Survival tables)
        if let Some(xcol) = node
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "XColumn")
        {
            let xtitle = child_text(xcol, "Title")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| match design {
                    StudyDesign::Survival => "Time".into(),
                    _ => "X".into(),
                });
            let vals = parse_subcolumns(xcol).into_iter().next().unwrap_or_default();
            columns.push(xtitle);
            col_data.push(vals);
        }

        // Row titles for Contingency tables
        let row_labels: Vec<String> = node
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "RowTitlesColumn")
            .map(parse_string_subcolumn)
            .unwrap_or_default();

        // One or more <YColumn> elements (each may hold 1+ replicate <Subcolumn>s)
        for (yi, ycol) in node
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "YColumn")
            .enumerate()
        {
            let base_title = child_text(ycol, "Title")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Group {}", yi + 1));
            let subs = parse_subcolumns(ycol);
            if subs.len() <= 1 {
                columns.push(base_title);
                col_data.push(subs.into_iter().next().unwrap_or_default());
            } else {
                for (si, sub_vals) in subs.into_iter().enumerate() {
                    columns.push(format!("{base_title} (Rep {})", si + 1));
                    col_data.push(sub_vals);
                }
            }
        }

        if columns.is_empty() {
            continue;
        }

        let nrows = col_data.iter().map(Vec::len).max().unwrap_or(0);
        let mut rows = Vec::with_capacity(nrows);
        for ri in 0..nrows {
            let mut row = Vec::with_capacity(columns.len());
            for col in &col_data {
                row.push(col.get(ri).copied().flatten());
            }
            rows.push(row);
        }

        let final_row_labels = if design == StudyDesign::Contingency {
            if row_labels.len() >= nrows {
                row_labels[..nrows].to_vec()
            } else {
                (0..nrows)
                    .map(|i| {
                        row_labels
                            .get(i)
                            .cloned()
                            .unwrap_or_else(|| format!("Row {}", i + 1))
                    })
                    .collect()
            }
        } else {
            Vec::new()
        };

        sheets.push(ExperimentSheet {
            id: next_id,
            title,
            design,
            columns,
            row_labels: final_row_labels,
            rows,
            source_note: Some(format!("Imported from Prism .pzfx ({table_type})")),
        });
        next_id += 1;
    }

    if sheets.is_empty() {
        return Err("No <Table> entries found in Prism .pzfx file.".into());
    }
    Ok(sheets)
}

fn child_text(node: roxmltree::Node<'_, '_>, tag: &str) -> Option<String> {
    let el = node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)?;
    let mut out = String::new();
    for desc in el.descendants() {
        if desc.is_text() {
            if let Some(t) = desc.text() {
                out.push_str(t);
            }
        }
    }
    Some(out.trim().to_string())
}

fn parse_subcolumns(col_node: roxmltree::Node<'_, '_>) -> Vec<Vec<Option<f64>>> {
    col_node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "Subcolumn")
        .map(|sub| {
            sub.children()
                .filter(|n| n.is_element() && n.tag_name().name() == "d")
                .map(|d| {
                    if d.attribute("Excluded") == Some("1") {
                        return None;
                    }
                    d.text().and_then(|t| t.trim().parse::<f64>().ok())
                })
                .collect()
        })
        .collect()
}

fn parse_string_subcolumn(col_node: roxmltree::Node<'_, '_>) -> Vec<String> {
    col_node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "Subcolumn")
        .map(|sub| {
            sub.children()
                .filter(|n| n.is_element() && n.tag_name().name() == "d")
                .map(|d| d.text().unwrap_or("").trim().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prism_pzfx_xy_and_oneway_tables_and_skips_excluded_cells() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<GraphPadPrismFile PrismXMLVersion="5.00">
  <Table ID="Table0" TableType="OneWay">
    <Title>Cytokine Assay</Title>
    <YColumn Width="81">
      <Title>Control</Title>
      <Subcolumn>
        <d>10.2</d>
        <d>11.0</d>
        <d Excluded="1">999.0</d>
      </Subcolumn>
    </YColumn>
    <YColumn Width="81">
      <Title>Drug A</Title>
      <Subcolumn>
        <d>18.5</d>
        <d>19.1</d>
      </Subcolumn>
    </YColumn>
  </Table>
  <Table ID="Table1" TableType="XY" XFormat="numbers" YFormat="replicates" Replicates="2">
    <Title>IC50 Curve</Title>
    <XColumn>
      <Title>Dose_uM</Title>
      <Subcolumn><d>0.01</d><d>0.1</d><d>1.0</d></Subcolumn>
    </XColumn>
    <YColumn>
      <Title>Inhibition</Title>
      <Subcolumn><d>95</d><d>50</d><d>5</d></Subcolumn>
      <Subcolumn><d>97</d><d>48</d><d>7</d></Subcolumn>
    </YColumn>
  </Table>
</GraphPadPrismFile>"#;

        let sheets = parse_pzfx(xml, 1).unwrap();
        assert_eq!(sheets.len(), 2);

        assert_eq!(sheets[0].design, StudyDesign::Column);
        assert_eq!(sheets[0].title, "Cytokine Assay");
        assert_eq!(sheets[0].columns, vec!["Control", "Drug A"]);
        // Row 2 Control was Excluded="1" -> None
        assert_eq!(sheets[0].rows[2][0], None);

        assert_eq!(sheets[1].design, StudyDesign::DoseResponseXY);
        assert_eq!(sheets[1].columns, vec!["Dose_uM", "Inhibition (Rep 1)", "Inhibition (Rep 2)"]);
        assert_eq!(sheets[1].rows.len(), 3);
        assert_eq!(sheets[1].rows[1][0], Some(0.1));
        assert_eq!(sheets[1].rows[1][1], Some(50.0));
        assert_eq!(sheets[1].rows[1][2], Some(48.0));
    }
}
