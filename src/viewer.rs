//! Reading tabular files for the viewer tabs.
//!
//! This module knows file formats and nothing about the editor or the
//! session, so it could back a standalone viewer. It reads a bounded number
//! of rows: the point of a viewer is to look at a file, and looking at a 40 GB
//! VCF must not mean loading it.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use bl_core::value::Value;

use crate::table::TableView;

/// Rows read from a file. The grid is virtualised, so this bounds memory and
/// load time, not rendering.
pub const MAX_ROWS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Csv,
    Tsv,
    Bed,
    Gff,
    Vcf,
    Fasta,
    Fastq,
    Sam,
    Bam,
    BigWig,
    Sav,
    Dta,
}

impl Format {
    /// The format of `path`, judged by extension (including `.gz` / `.bgz`
    /// compressed text formats), if the viewer reads it.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "bam" => return Some(Self::Bam),
            "bw" | "bigwig" => return Some(Self::BigWig),
            "sav" | "zsav" => return Some(Self::Sav),
            "dta" => return Some(Self::Dta),
            "gz" | "bgz" => {
                let inner = Path::new(path.file_stem()?)
                    .extension()?
                    .to_str()?
                    .to_ascii_lowercase();
                return Self::from_text_extension(&inner);
            }
            _ => Self::from_text_extension(&extension),
        }
    }

    fn from_text_extension(extension: &str) -> Option<Self> {
        Some(match extension {
            "csv" => Self::Csv,
            "tsv" | "tab" => Self::Tsv,
            "bed" => Self::Bed,
            "gff" | "gff3" | "gtf" => Self::Gff,
            "vcf" => Self::Vcf,
            "fa" | "fasta" | "fna" | "faa" | "ffn" => Self::Fasta,
            "fq" | "fastq" => Self::Fastq,
            "sam" => Self::Sam,
            _ => return None,
        })
    }

    /// The name people use for the format.
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Bed => "BED",
            Self::Gff => "GFF",
            Self::Vcf => "VCF",
            Self::Fasta => "FASTA",
            Self::Fastq => "FASTQ",
            Self::Sam => "SAM",
            Self::Bam => "BAM",
            Self::BigWig => "bigWig",
            Self::Sav => "SPSS .sav",
            Self::Dta => "Stata .dta",
        }
    }

    /// The BioLang builtin that reads this format, for "Load into session".
    pub fn reader(self) -> &'static str {
        match self {
            Self::Csv => "read_csv",
            Self::Tsv => "read_tsv",
            Self::Bed => "read_bed",
            Self::Gff => "read_gff",
            Self::Vcf => "read_vcf",
            Self::Fasta => "read_fasta",
            Self::Fastq => "read_fastq",
            Self::Sam => "read_sam",
            Self::Bam => "read_bam",
            Self::BigWig => "read_bigwig",
            Self::Sav => "read_sav",
            Self::Dta => "read_dta",
        }
    }
}

fn is_gzipped(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gz") || ext.eq_ignore_ascii_case("bgz"))
}

pub struct Loaded {
    pub view: TableView,
    /// 0-based index of the first row in `view.rows` within the file.
    pub offset: usize,
    /// The file has more rows after `offset + view.rows.len()`.
    pub truncated: bool,
}

const BED_COLUMNS: [&str; 12] = [
    "chrom",
    "start",
    "end",
    "name",
    "score",
    "strand",
    "thickStart",
    "thickEnd",
    "itemRgb",
    "blockCount",
    "blockSizes",
    "blockStarts",
];

const GFF_COLUMNS: [&str; 9] = [
    "seqid",
    "source",
    "type",
    "start",
    "end",
    "score",
    "strand",
    "phase",
    "attributes",
];

const BAM_COLUMNS: [&str; 11] = [
    "qname", "flag", "rname", "pos", "mapq", "cigar", "rnext", "pnext", "tlen", "seq", "qual",
];

const BIGWIG_COLUMNS: [&str; 4] = ["chrom", "start", "end", "value"];

/// Read the first page (up to [`MAX_ROWS`] rows) of `path`.
pub fn load(path: &Path, format: Format) -> Result<Loaded, String> {
    load_page(path, format, 0, MAX_ROWS)
}

/// Read up to `limit` rows of `path` starting at 0-based row `offset`.
pub fn load_page(
    path: &Path,
    format: Format,
    offset: usize,
    limit: usize,
) -> Result<Loaded, String> {
    let limit = limit.max(1);
    match format {
        Format::Bam => return load_bam(path, offset, limit),
        Format::BigWig => return load_bigwig(path, offset, limit),
        Format::Sav => return load_stat_file(path, true, offset, limit),
        Format::Dta => return load_stat_file(path, false, offset, limit),
        _ => {}
    }

    let file = File::open(path).map_err(|error| format!("Cannot open the file: {error}"))?;
    let reader: Box<dyn BufRead> = if is_gzipped(path) {
        Box::new(BufReader::new(flate2::read::MultiGzDecoder::new(file)))
    } else {
        Box::new(BufReader::new(file))
    };
    match format {
        Format::Csv => load_csv(reader, offset, limit),
        Format::Tsv => load_lines(reader, Header::FirstLine, LineMode::Tsv, offset, limit),
        Format::Bed => load_lines(reader, Header::Fixed(&BED_COLUMNS), LineMode::Bed, offset, limit),
        Format::Gff => load_lines(reader, Header::Fixed(&GFF_COLUMNS), LineMode::Gff, offset, limit),
        Format::Vcf => load_lines(reader, Header::VcfLine, LineMode::Vcf, offset, limit),
        Format::Fasta => load_fasta(reader, offset, limit),
        Format::Fastq => load_fastq(reader, offset, limit),
        Format::Sam => load_sam(reader, offset, limit),
        Format::Bam | Format::BigWig | Format::Sav | Format::Dta => unreachable!(),
    }
}

fn load_stat_file(
    path: &Path,
    is_sav: bool,
    offset: usize,
    limit: usize,
) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("Cannot read the file: {error}"))?;
    let table = if is_sav {
        bl_runtime::stat_formats::parse_sav_bytes(&bytes)
    } else {
        bl_runtime::stat_formats::parse_dta_bytes(&bytes)
    }
    .map_err(|error| format!("{error}"))?;

    let total_rows = table.num_rows();
    let start = offset.min(total_rows);
    let end = (start + limit).min(total_rows);
    let truncated = end < total_rows;
    let types: Vec<&'static str> = table.column_types();
    let rows: Vec<Vec<String>> = table.rows[start..end]
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(ci, val)| {
                    if table.is_missing(ci, val) {
                        if matches!(val, Value::Nil) {
                            String::new()
                        } else {
                            format!("{val} [missing]")
                        }
                    } else if let Some(lbl) = table.value_label(ci, val) {
                        format!("{val} ({lbl})")
                    } else {
                        match val {
                            Value::Nil => String::new(),
                            Value::Str(s) => s.clone(),
                            other => format!("{other}"),
                        }
                    }
                })
                .collect()
        })
        .collect();
    Ok(Loaded {
        view: TableView {
            columns: table.columns,
            types,
            rows,
            total_rows,
        },
        offset: start,
        truncated,
    })
}

#[derive(Clone, Copy)]
enum LineMode {
    Tsv,
    Bed,
    Gff,
    Vcf,
}

enum Header {
    /// The first data line names the columns.
    FirstLine,
    /// The format defines the columns; the file has no header.
    Fixed(&'static [&'static str]),
    /// The `#CHROM ...` line names the columns.
    VcfLine,
}

fn load_csv(reader: impl std::io::Read, offset: usize, limit: usize) -> Result<Loaded, String> {
    let mut csv = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(reader);
    let columns: Vec<String> = csv
        .headers()
        .map_err(|error| format!("Cannot read the header: {error}"))?
        .iter()
        .map(str::to_string)
        .collect();
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut seen = 0usize;
    for record in csv.records() {
        let record = record.map_err(|error| format!("Cannot read a row: {error}"))?;
        if seen < offset {
            seen += 1;
            continue;
        }
        if rows.len() == limit {
            truncated = true;
            break;
        }
        rows.push(record.iter().map(str::to_string).collect());
    }
    Ok(finish(columns, rows, offset, truncated))
}

fn load_lines(
    reader: impl BufRead,
    header: Header,
    mode: LineMode,
    offset: usize,
    limit: usize,
) -> Result<Loaded, String> {
    let mut columns: Option<Vec<String>> = match &header {
        Header::Fixed(names) => Some(names.iter().map(|name| name.to_string()).collect()),
        _ => None,
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;
    let mut seen = 0usize;

    for line in reader.lines() {
        let line = line.map_err(|error| format!("Cannot read the file as text: {error}"))?;
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        match mode {
            LineMode::Tsv => {}
            LineMode::Bed => {
                if line.starts_with('#') || bl_core::bio_core::bed_header::is_bed_header_line(line)
                {
                    continue;
                }
            }
            LineMode::Gff => {
                // GFF3 files may embed reference sequences after `##FASTA`;
                // everything from that directive onwards is sequence, not rows.
                if line.starts_with("##FASTA") {
                    break;
                }
                if line.starts_with('#') {
                    continue;
                }
            }
            LineMode::Vcf => {
                if line.starts_with("##") {
                    continue;
                }
            }
        }
        if columns.is_none() {
            let names = match header {
                Header::VcfLine => line.trim_start_matches('#'),
                _ => line,
            };
            columns = Some(names.split('\t').map(str::to_string).collect());
            continue;
        }
        if seen < offset {
            seen += 1;
            continue;
        }
        if rows.len() == limit {
            truncated = true;
            break;
        }
        rows.push(line.split('\t').map(str::to_string).collect());
    }

    Ok(finish(columns.unwrap_or_default(), rows, offset, truncated))
}

fn load_bam(path: &Path, offset: usize, limit: usize) -> Result<Loaded, String> {
    let path_str = path.to_string_lossy();
    let value = bl_bio::io::read_bam_stream(&path_str)
        .map_err(|error| format!("Cannot read BAM file: {error}"))?;
    let Value::Stream(stream) = value else {
        return Err("BAM reader did not return a stream".to_string());
    };
    Ok(load_record_stream(stream, &BAM_COLUMNS, offset, limit))
}

fn load_bigwig(path: &Path, offset: usize, limit: usize) -> Result<Loaded, String> {
    let path_str = path.to_string_lossy();
    let value = bl_bio::bigwig::bigwig_stream(&path_str, None)
        .map_err(|error| format!("Cannot read bigWig file: {error}"))?;
    let Value::Stream(stream) = value else {
        return Err("bigWig reader did not return a stream".to_string());
    };
    Ok(load_record_stream(stream, &BIGWIG_COLUMNS, offset, limit))
}

fn load_record_stream(
    stream: bl_core::value::StreamValue,
    columns: &[&str],
    offset: usize,
    limit: usize,
) -> Loaded {
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut seen = 0usize;
    while let Some(value) = stream.next() {
        let Value::Record(record) = value else {
            continue;
        };
        if seen < offset {
            seen += 1;
            continue;
        }
        if rows.len() == limit {
            truncated = true;
            break;
        }
        let row = columns
            .iter()
            .map(|&name| match record.get(name) {
                Some(Value::Nil) | None => String::new(),
                Some(Value::Str(s)) => s.clone(),
                Some(other) => other.to_string(),
            })
            .collect();
        rows.push(row);
    }
    finish(
        columns.iter().map(|name| name.to_string()).collect(),
        rows,
        offset,
        truncated,
    )
}

/// Sequence shown per record. The grid is for finding a record, not reading
/// a chromosome.
const SEQUENCE_PREVIEW: usize = 60;

/// Bytes of FASTA read. Records are bounded by count everywhere else, but one
/// FASTA record can be a whole chromosome, so a genome needs a byte limit too.
const MAX_FASTA_BYTES: usize = 256 * 1024 * 1024;

/// A FASTA record being read: only its summary is kept, never the sequence.
struct FastaRecord {
    id: String,
    description: String,
    length: usize,
    gc: usize,
    nucleotide: bool,
    preview: String,
}

impl FastaRecord {
    fn new(header: &str) -> Self {
        let (id, description) = header.split_once(char::is_whitespace).unwrap_or((header, ""));
        Self {
            id: id.to_string(),
            description: description.trim().to_string(),
            length: 0,
            gc: 0,
            nucleotide: true,
            preview: String::new(),
        }
    }

    fn add(&mut self, line: &str) {
        for byte in line.bytes() {
            match byte.to_ascii_uppercase() {
                b'G' | b'C' => self.gc += 1,
                b'A' | b'T' | b'U' | b'N' | b'-' | b'*' => {}
                _ => self.nucleotide = false,
            }
        }
        self.length += line.len();
        if self.preview.len() < SEQUENCE_PREVIEW {
            let room = SEQUENCE_PREVIEW - self.preview.len();
            self.preview.extend(line.chars().take(room));
        }
    }

    fn into_row(self) -> Vec<String> {
        // GC content means nothing for a protein, so it is left blank there.
        let gc = if self.nucleotide && self.length > 0 {
            format!("{:.1}", 100.0 * self.gc as f64 / self.length as f64)
        } else {
            String::new()
        };
        vec![
            self.id,
            self.description,
            self.length.to_string(),
            gc,
            preview(self.preview, self.length),
        ]
    }
}

fn preview(mut shown: String, length: usize) -> String {
    if length > shown.len() {
        shown.push('…');
    }
    shown
}

fn load_fasta(reader: impl BufRead, offset: usize, limit: usize) -> Result<Loaded, String> {
    let mut rows = Vec::new();
    let mut current: Option<FastaRecord> = None;
    let mut truncated = false;
    let mut bytes = 0;
    let mut seen = 0usize;

    for line in reader.lines() {
        let line = line.map_err(|error| format!("Cannot read the file as text: {error}"))?;
        let line_len = line.len() + 1;
        let line = line.trim_end();
        if let Some(header) = line.strip_prefix('>') {
            if let Some(record) = current.take() {
                rows.push(record.into_row());
            }
            if seen < offset {
                seen += 1;
                continue;
            }
            if rows.len() == limit {
                truncated = true;
                break;
            }
            bytes += line_len;
            current = Some(FastaRecord::new(header));
        } else if let Some(record) = &mut current {
            bytes += line_len;
            if bytes > MAX_FASTA_BYTES {
                // The record in progress is incomplete, and a wrong length is
                // worse than a missing row.
                current = None;
                truncated = true;
                break;
            }
            record.add(line);
        }
    }
    if let Some(record) = current {
        rows.push(record.into_row());
    }
    if rows.is_empty() && truncated {
        return Err("The first record is larger than the viewer reads (256 MB)".to_string());
    }
    let columns = ["id", "description", "length", "gc_percent", "sequence"];
    Ok(finish(
        columns.iter().map(|name| name.to_string()).collect(),
        rows,
        offset,
        truncated,
    ))
}

fn load_fastq(reader: impl BufRead, offset: usize, limit: usize) -> Result<Loaded, String> {
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut seen = 0usize;
    let mut lines = reader.lines();
    let mut next = || -> Result<Option<String>, String> {
        lines
            .next()
            .transpose()
            .map_err(|error| format!("Cannot read the file as text: {error}"))
    };

    while let Some(header) = next()? {
        let header = header.trim_end();
        if header.is_empty() {
            continue;
        }
        let Some(header) = header.strip_prefix('@') else {
            return Err(format!(
                "Record {} does not start with '@'; this is not four-line FASTQ",
                seen + rows.len() + 1
            ));
        };
        let sequence = next()?.unwrap_or_default();
        let _separator = next()?;
        let quality = next()?.unwrap_or_default();
        if seen < offset {
            seen += 1;
            continue;
        }
        if rows.len() == limit {
            truncated = true;
            break;
        }
        let (sequence, quality) = (sequence.trim_end(), quality.trim_end());
        // Phred+33, which is what every current instrument writes.
        let mean_quality = if quality.is_empty() {
            String::new()
        } else {
            let total: usize = quality.bytes().map(|byte| byte.saturating_sub(33) as usize).sum();
            format!("{:.1}", total as f64 / quality.len() as f64)
        };
        let id = header.split_whitespace().next().unwrap_or_default();
        rows.push(vec![
            id.to_string(),
            sequence.len().to_string(),
            mean_quality,
            preview(sequence.chars().take(SEQUENCE_PREVIEW).collect(), sequence.len()),
        ]);
    }
    let columns = ["id", "length", "mean_quality", "sequence"];
    Ok(finish(
        columns.iter().map(|name| name.to_string()).collect(),
        rows,
        offset,
        truncated,
    ))
}

const SAM_COLUMNS: [&str; 12] = [
    "qname", "flag", "rname", "pos", "mapq", "cigar", "rnext", "pnext", "tlen", "seq", "qual",
    "tags",
];

fn load_sam(reader: impl BufRead, offset: usize, limit: usize) -> Result<Loaded, String> {
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut seen = 0usize;
    for line in reader.lines() {
        let line = line.map_err(|error| format!("Cannot read the file as text: {error}"))?;
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('@') {
            continue;
        }
        if seen < offset {
            seen += 1;
            continue;
        }
        if rows.len() == limit {
            truncated = true;
            break;
        }
        // The optional fields vary by read, so they share one column.
        rows.push(
            line.splitn(SAM_COLUMNS.len(), '\t')
                .map(|field| field.replace('\t', " "))
                .collect(),
        );
    }
    Ok(finish(
        SAM_COLUMNS.iter().map(|name| name.to_string()).collect(),
        rows,
        offset,
        truncated,
    ))
}

fn finish(
    mut columns: Vec<String>,
    mut rows: Vec<Vec<String>>,
    offset: usize,
    truncated: bool,
) -> Loaded {
    // A fixed-column format names more columns than most files use (BED has
    // twelve, most files three to six), and a ragged file can have rows wider
    // than its header. Fit the columns to the data either way.
    let widest = rows.iter().map(Vec::len).max().unwrap_or(columns.len());
    if !rows.is_empty() {
        columns.truncate(widest.max(1));
    }
    while columns.len() < widest {
        columns.push(format!("column_{}", columns.len() + 1));
    }
    for row in &mut rows {
        row.resize(columns.len(), String::new());
    }
    let types = (0..columns.len())
        .map(|index| column_type(rows.iter().map(|row| row[index].as_str())))
        .collect();
    let total_rows = rows.len();
    Loaded {
        view: TableView {
            columns,
            types,
            rows,
            total_rows,
        },
        offset,
        truncated,
    }
}

/// `int`, `dbl`, or `str`, in the same vocabulary the session's tables use.
/// Empty cells and the usual missing-value markers do not decide the type.
fn column_type<'a>(cells: impl Iterator<Item = &'a str>) -> &'static str {
    let mut saw_number = false;
    let mut all_int = true;
    for cell in cells {
        if matches!(cell, "" | "." | "NA" | "NaN" | "nan") {
            continue;
        }
        if cell.parse::<i64>().is_ok() {
            saw_number = true;
        } else if cell.parse::<f64>().is_ok() {
            saw_number = true;
            all_int = false;
        } else {
            return "str";
        }
    }
    match (saw_number, all_int) {
        (false, _) => "str",
        (true, true) => "int",
        (true, false) => "dbl",
    }
}

/// The BioLang statement that reads `path` into a variable. `reserved` says
/// which names must not be shadowed (keywords and builtins): a file called
/// `table.csv` must not replace the `table` function.
pub fn load_statement(path: &Path, format: Format, reserved: impl Fn(&str) -> bool) -> String {
    let mut name = variable_name(path);
    if reserved(&name) {
        name.push_str("_data");
    }
    // Forward slashes work on every platform and need no escaping.
    let text = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace('"', "\\\"");
    format!("let {name} = {}(\"{text}\")", format.reader())
}

/// A variable name for the table read from `path`: the file stem (stripping an
/// outer `.gz`/`.bgz` first), reduced to what an identifier allows.
pub fn variable_name(path: &Path) -> String {
    let effective = if is_gzipped(path) {
        path.file_stem().map(Path::new).unwrap_or(path)
    } else {
        path
    };
    let stem = effective
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut name: String = stem
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name.starts_with(|first: char| first.is_ascii_digit()) {
        name.insert_str(0, "data_");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn recognises_formats_by_extension() {
        assert_eq!(Format::of(Path::new("a/Calls.VCF")), Some(Format::Vcf));
        assert_eq!(Format::of(Path::new("a/calls.vcf.gz")), Some(Format::Vcf));
        assert_eq!(Format::of(Path::new("peaks.bed.bgz")), Some(Format::Bed));
        assert_eq!(Format::of(Path::new("genes.gtf")), Some(Format::Gff));
        assert_eq!(Format::of(Path::new("reads.bam")), Some(Format::Bam));
        assert_eq!(Format::of(Path::new("signal.bw")), Some(Format::BigWig));
        assert_eq!(Format::of(Path::new("signal.bigWig")), Some(Format::BigWig));
        assert_eq!(Format::of(Path::new("reads.bam.gz")), None);
        assert_eq!(Format::of(Path::new("archive.gz")), None);
        assert_eq!(Format::of(Path::new("README")), None);
    }

    #[test]
    fn csv_keeps_quoted_commas_and_infers_types() {
        let loaded = load_csv(
            Cursor::new("gene,note,length,score\nTP53,\"a, b\",19149,0.5\nEGFR,,188307,NA\n"),
            0,
            MAX_ROWS,
        )
        .unwrap();
        assert_eq!(loaded.view.columns, ["gene", "note", "length", "score"]);
        assert_eq!(loaded.view.types, ["str", "str", "int", "dbl"]);
        assert_eq!(loaded.view.rows[0][1], "a, b");
        assert!(!loaded.truncated);
    }

    #[test]
    fn bed_has_no_header_and_only_the_columns_it_uses() {
        let text = "track name=peaks\nbrowser position chr1:1-100\nchr1\t10\t20\tp1\n# note\ntrack1\t30\t40\tp2\n";
        let loaded = load_lines(
            Cursor::new(text),
            Header::Fixed(&BED_COLUMNS),
            LineMode::Bed,
            0,
            MAX_ROWS,
        )
        .unwrap();
        assert_eq!(loaded.view.columns, ["chrom", "start", "end", "name"]);
        assert_eq!(loaded.view.types, ["str", "int", "int", "str"]);
        // A contig named `track1` is data, not a UCSC track header.
        assert_eq!(loaded.view.rows.len(), 2);
        assert_eq!(loaded.view.rows[1][0], "track1");
    }

    #[test]
    fn gff_stops_at_embedded_fasta() {
        let text = "##gff-version 3\nchr1\t.\tgene\t1\t100\t.\t+\t.\tID=g1\n##FASTA\n>chr1\nACGTACGT\n";
        let loaded = load_lines(
            Cursor::new(text),
            Header::Fixed(&GFF_COLUMNS),
            LineMode::Gff,
            0,
            MAX_ROWS,
        )
        .unwrap();
        assert_eq!(loaded.view.rows.len(), 1);
        assert_eq!(loaded.view.rows[0][0], "chr1");
        assert_eq!(loaded.view.rows[0][2], "gene");
    }

    #[test]
    fn vcf_takes_its_columns_from_the_chrom_line() {
        let text = "##fileformat=VCFv4.2\n##source=x\n#CHROM\tPOS\tID\tREF\tALT\nchr1\t100\t.\tA\tG\n";
        let loaded =
            load_lines(Cursor::new(text), Header::VcfLine, LineMode::Vcf, 0, MAX_ROWS).unwrap();
        assert_eq!(loaded.view.columns, ["CHROM", "POS", "ID", "REF", "ALT"]);
        assert_eq!(loaded.view.rows, [["chr1", "100", ".", "A", "G"]]);
        // "." is VCF's missing value and does not make ID a number or POS a string.
        assert_eq!(loaded.view.types[1], "int");
        assert_eq!(loaded.view.types[2], "str");
    }

    #[test]
    fn fasta_summarises_records_without_keeping_sequences() {
        let long = "ACGT".repeat(40);
        let text = format!(">chr1 test contig\nGGCC\nAATT\n>prot\nMKVLE\n>long\n{long}\n");
        let loaded = load_fasta(Cursor::new(text), 0, MAX_ROWS).unwrap();
        assert_eq!(
            loaded.view.columns,
            ["id", "description", "length", "gc_percent", "sequence"]
        );
        assert_eq!(loaded.view.rows[0], ["chr1", "test contig", "8", "50.0", "GGCCAATT"]);
        // A protein has no GC content.
        assert_eq!(loaded.view.rows[1], ["prot", "", "5", "", "MKVLE"]);
        assert_eq!(loaded.view.rows[2][2], "160");
        assert!(loaded.view.rows[2][4].ends_with('…'));
        assert_eq!(loaded.view.rows[2][4].chars().count(), SEQUENCE_PREVIEW + 1);
    }

    #[test]
    fn fastq_reports_length_and_mean_quality() {
        let loaded =
            load_fastq(Cursor::new("@r1 lane=1\nACGT\n+\nII5I\n@r2\nAC\n+\n!!\n"), 0, MAX_ROWS)
                .unwrap();
        assert_eq!(loaded.view.columns, ["id", "length", "mean_quality", "sequence"]);
        assert_eq!(loaded.view.rows[0], ["r1", "4", "35.0", "ACGT"]);
        assert_eq!(loaded.view.rows[1], ["r2", "2", "0.0", "AC"]);
        assert!(load_fastq(Cursor::new(">not fastq\nACGT\n"), 0, MAX_ROWS).is_err());
    }

    #[test]
    fn sam_skips_the_header_and_gathers_optional_fields() {
        let text = "@HD\tVN:1.6\nr1\t99\tchr1\t100\t60\t4M\t=\t200\t104\tACGT\tIIII\tRG:Z:s1\tNM:i:0\n";
        let loaded = load_sam(Cursor::new(text), 0, MAX_ROWS).unwrap();
        assert_eq!(loaded.view.columns.len(), 12);
        assert_eq!(loaded.view.rows.len(), 1);
        assert_eq!(loaded.view.rows[0][3], "100");
        assert_eq!(loaded.view.rows[0][11], "RG:Z:s1 NM:i:0");
        assert_eq!(loaded.view.types[3], "int");
    }

    #[test]
    fn ragged_rows_are_padded_rather_than_dropped() {
        let loaded = load_lines(
            Cursor::new("a\tb\n1\n2\t3\t4\n"),
            Header::FirstLine,
            LineMode::Tsv,
            0,
            MAX_ROWS,
        )
        .unwrap();
        assert_eq!(loaded.view.columns, ["a", "b", "column_3"]);
        assert_eq!(loaded.view.rows, [["1", "", ""], ["2", "3", "4"]]);
    }

    #[test]
    fn stops_at_the_row_limit_and_says_so() {
        let mut text = String::from("n\n");
        for index in 0..MAX_ROWS + 5 {
            text.push_str(&index.to_string());
            text.push('\n');
        }
        let loaded =
            load_lines(Cursor::new(text), Header::FirstLine, LineMode::Tsv, 0, MAX_ROWS).unwrap();
        assert_eq!(loaded.view.rows.len(), MAX_ROWS);
        assert!(loaded.truncated);
    }

    #[test]
    fn loads_arbitrary_pages_beyond_the_first_window() {
        let csv_text = "id,val\nr0,0\nr1,1\nr2,2\nr3,3\nr4,4\n";
        let p0 = load_csv(Cursor::new(csv_text), 0, 2).unwrap();
        assert_eq!(p0.offset, 0);
        assert!(p0.truncated);
        assert_eq!(p0.view.rows, [["r0", "0"], ["r1", "1"]]);

        let p1 = load_csv(Cursor::new(csv_text), 2, 2).unwrap();
        assert_eq!(p1.offset, 2);
        assert!(p1.truncated);
        assert_eq!(p1.view.rows, [["r2", "2"], ["r3", "3"]]);

        let p2 = load_csv(Cursor::new(csv_text), 4, 2).unwrap();
        assert_eq!(p2.offset, 4);
        assert!(!p2.truncated);
        assert_eq!(p2.view.rows, [["r4", "4"]]);

        let fasta = ">a\nAC\n>b\nGT\n>c\nGG\n";
        let fp1 = load_fasta(Cursor::new(fasta), 1, 1).unwrap();
        assert_eq!(fp1.view.rows.len(), 1);
        assert_eq!(fp1.view.rows[0][0], "b");
        assert!(fp1.truncated);

        let fastq = "@r1\nAC\n+\nII\n@r2\nGT\n+\nII\n@r3\nGG\n+\nII\n";
        let qp1 = load_fastq(Cursor::new(fastq), 1, 2).unwrap();
        assert_eq!(qp1.view.rows.len(), 2);
        assert_eq!(qp1.view.rows[0][0], "r2");
        assert_eq!(qp1.view.rows[1][0], "r3");
        assert!(!qp1.truncated);
    }

    #[test]
    fn gzip_compressed_text_files_load_transparently() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("biolang-studio-gz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calls.vcf.gz");
        {
            let file = File::create(&path).unwrap();
            let mut encoder =
                flate2::write::GzEncoder::new(file, flate2::Compression::default());
            encoder
                .write_all(b"##fileformat=VCFv4.2\n#CHROM\tPOS\tID\tREF\tALT\nchr1\t42\t.\tA\tT\n")
                .unwrap();
            encoder.finish().unwrap();
        }
        let format = Format::of(&path).unwrap();
        assert_eq!(format, Format::Vcf);
        let loaded = load(&path, format).unwrap();
        assert_eq!(loaded.view.columns, ["CHROM", "POS", "ID", "REF", "ALT"]);
        assert_eq!(loaded.view.rows, [["chr1", "42", ".", "A", "T"]]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn variable_names_are_valid_identifiers() {
        assert_eq!(variable_name(Path::new("data/Gene Counts.csv")), "gene_counts");
        assert_eq!(variable_name(Path::new("1000g.vcf")), "data_1000g");
        assert_eq!(variable_name(Path::new("chip-peaks.bed")), "chip_peaks");
        assert_eq!(variable_name(Path::new("calls.vcf.gz")), "calls");
        assert_eq!(variable_name(Path::new("peaks.bed.bgz")), "peaks");
    }

    #[test]
    fn load_statements_avoid_reserved_names() {
        let reserved = |name: &str| name == "table";
        assert_eq!(
            load_statement(Path::new("C:\\data\\table.csv"), Format::Csv, reserved),
            "let table_data = read_csv(\"C:/data/table.csv\")"
        );
        assert_eq!(
            load_statement(Path::new("peaks.bed"), Format::Bed, reserved),
            "let peaks = read_bed(\"peaks.bed\")"
        );
    }

    #[test]
    fn the_sample_files_load() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/examples/sample-data");
        for name in [
            "annotations.gff",
            "calls.vcf",
            "chip_peaks.bed",
            "contigs.fa",
            "counts.tsv",
            "data.sam",
            "gene_counts.csv",
            "reads.fq",
        ] {
            let path = samples.join(name);
            let format = Format::of(&path).unwrap();
            let loaded = load(&path, format).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(!loaded.view.rows.is_empty(), "{name} has no rows");
            assert!(!loaded.view.columns.is_empty(), "{name} has no columns");
        }
    }
}
