//! Multi-track genomic region loader and layout math for the native Genome
//! Browser tab.
//!
//! Uses `bl-bio`'s indexed readers (`.bai`/`.csi` for BAM, `.tbi`/`.csi` for
//! BGZF VCF/BED/GFF, native R-tree for bigWig) whenever an index is present,
//! and falls back cleanly to bounded streaming scans for unindexed plain or
//! gzipped files so both 50 GB BAMs and tiny local sample files work seamlessly.

use std::path::{Path, PathBuf};

use bl_core::value::Value;

use crate::session::group_thousands;
use crate::viewer::{self, Format};

/// Maximum discrete features retained per track per viewport window so zooming
/// out to a full chromosome stays responsive.
pub const MAX_TRACK_FEATURES: usize = 2_000;
/// Number of horizontal bins for coverage and bigWig signal histograms.
pub const SIGNAL_BINS: usize = 96;
/// Maximum stacked lanes for interval and read pileup tracks.
pub const MAX_LANES: usize = 10;

/// A 1-based inclusive genomic interval (`chrom:start-end`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub chrom: String,
    pub start: u64,
    pub end: u64,
}

impl Region {
    pub fn new(chrom: impl Into<String>, start: u64, end: u64) -> Self {
        let start = start.max(1);
        let end = end.max(start);
        Self {
            chrom: chrom.into(),
            start,
            end,
        }
    }

    /// Parse `chr17:7,661,779-7,687,538` or single position `chr17:7661779`
    /// (expanded to a 1 kb window centered on that coordinate).
    pub fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        let Some((chrom, coords)) = trimmed.rsplit_once(':') else {
            return Err("Write a region like chr17:7661779-7687538".to_string());
        };
        let chrom = chrom.trim();
        if chrom.is_empty() {
            return Err("Missing chromosome name before ':'".to_string());
        }
        let cleaned = coords.replace(',', "");
        if let Some((start_s, end_s)) = cleaned.split_once('-') {
            let start: u64 = start_s
                .trim()
                .parse()
                .map_err(|_| format!("Invalid start coordinate: '{}'", start_s.trim()))?;
            let end: u64 = end_s
                .trim()
                .parse()
                .map_err(|_| format!("Invalid end coordinate: '{}'", end_s.trim()))?;
            if start == 0 || end < start {
                return Err("Coordinates must be 1-based with start <= end".to_string());
            }
            Ok(Self {
                chrom: chrom.to_string(),
                start,
                end,
            })
        } else {
            let pos: u64 = cleaned
                .trim()
                .parse()
                .map_err(|_| format!("Invalid coordinate: '{}'", coords.trim()))?;
            if pos == 0 {
                return Err("Coordinate must be >= 1".to_string());
            }
            Ok(Self::new(chrom, pos.saturating_sub(500).max(1), pos + 500))
        }
    }

    pub fn span(&self) -> u64 {
        self.end.saturating_sub(self.start) + 1
    }

    pub fn format(&self) -> String {
        format!(
            "{}:{}-{}",
            self.chrom,
            group_thousands(self.start as usize),
            group_thousands(self.end as usize)
        )
    }

    /// Format region without commas for `bl-bio` query calls.
    pub fn query_string(&self) -> String {
        format!("{}:{}-{}", self.chrom, self.start, self.end)
    }

    pub fn span_label(&self) -> String {
        let bp = self.span();
        if bp >= 1_000_000 {
            format!("{:.2} Mb", bp as f64 / 1_000_000.0)
        } else if bp >= 1_000 {
            format!("{:.1} kb", bp as f64 / 1_000.0)
        } else {
            format!("{bp} bp")
        }
    }

    pub fn pan_left(&self) -> Self {
        let shift = (self.span() / 4).max(1);
        let new_start = self.start.saturating_sub(shift).max(1);
        let actual_shift = self.start - new_start;
        Self {
            chrom: self.chrom.clone(),
            start: new_start,
            end: self.end.saturating_sub(actual_shift).max(new_start),
        }
    }

    pub fn pan_right(&self) -> Self {
        let shift = (self.span() / 4).max(1);
        Self {
            chrom: self.chrom.clone(),
            start: self.start.saturating_add(shift),
            end: self.end.saturating_add(shift),
        }
    }

    pub fn zoom_in(&self) -> Self {
        let mid = self.start + self.span() / 2;
        let half = (self.span() / 4).max(10);
        let start = mid.saturating_sub(half).max(1);
        Self::new(self.chrom.clone(), start, start + half * 2 - 1)
    }

    pub fn zoom_out(&self) -> Self {
        let mid = self.start + self.span() / 2;
        let half = self.span().max(10);
        let start = mid.saturating_sub(half).max(1);
        Self::new(self.chrom.clone(), start, start.saturating_add(half * 2 - 1))
    }

    /// Map a 1-based genomic span `[feat_start, feat_end]` to normalized
    /// `(left, width)` fractions inside `[0.0, 1.0]`.
    pub fn project(&self, feat_start: u64, feat_end: u64) -> (f32, f32) {
        let span = self.span().max(1) as f64;
        let clamped_start = feat_start.clamp(self.start, self.end);
        let clamped_end = feat_end.clamp(self.start, self.end);
        let left = ((clamped_start - self.start) as f64 / span).clamp(0.0, 1.0) as f32;
        let right = (((clamped_end - self.start + 1) as f64) / span).clamp(0.0, 1.0) as f32;
        let width = (right - left).max(0.004).min(1.0 - left);
        (left, width)
    }
}

/// Whether `format` is a genomic track format supported by the Genome Browser.
pub fn is_track_format(format: Format) -> bool {
    matches!(
        format,
        Format::Bed | Format::Gff | Format::Vcf | Format::Sam | Format::Bam | Format::BigWig
    )
}

#[derive(Debug, Clone)]
pub struct IntervalFeature {
    pub start: u64,
    pub end: u64,
    pub label: String,
    pub reverse_strand: bool,
    pub lane: usize,
}

#[derive(Debug, Clone)]
pub struct VariantFeature {
    pub pos: u64,
    pub ref_allele: String,
    pub alt_allele: String,
    pub qual: String,
    pub passed: bool,
}

#[derive(Debug, Clone)]
pub struct ReadFeature {
    pub start: u64,
    pub end: u64,
    pub qname: String,
    pub mapq: u8,
    pub reverse_strand: bool,
    pub lane: usize,
}

#[derive(Debug, Clone)]
pub enum TrackContent {
    Intervals {
        features: Vec<IntervalFeature>,
        lanes: usize,
    },
    Variants {
        variants: Vec<VariantFeature>,
    },
    Alignments {
        reads: Vec<ReadFeature>,
        lanes: usize,
        coverage: Vec<u32>,
        max_depth: u32,
    },
    Signal {
        bins: Vec<f64>,
        max_value: f64,
    },
}

#[derive(Debug, Clone)]
pub struct TrackData {
    pub path: PathBuf,
    pub name: String,
    pub format: Format,
    pub indexed: bool,
    pub feature_count: usize,
    pub truncated: bool,
    pub note: Option<String>,
    pub content: TrackContent,
}

/// Inspect the first few records of `path` to pick a sensible starting region
/// so opening a file in Genome Browser shows data right away.
pub fn detect_initial_region(path: &Path, format: Format) -> Option<Region> {
    let loaded = viewer::load_page(path, format, 0, 50).ok()?;
    let view = &loaded.view;
    let first = view.rows.first()?;
    let (chrom, start, end) = match format {
        Format::Bed => (
            first.first()?.as_str(),
            first.get(1)?.parse::<u64>().ok()?.saturating_add(1),
            first.get(2)?.parse::<u64>().ok()?,
        ),
        Format::Gff => (
            first.first()?.as_str(),
            first.get(3)?.parse::<u64>().ok()?,
            first.get(4)?.parse::<u64>().ok()?,
        ),
        Format::Vcf => {
            let pos = first.get(1)?.parse::<u64>().ok()?;
            (first.first()?.as_str(), pos, pos)
        }
        Format::Sam | Format::Bam => {
            let chrom = first.get(2)?.as_str();
            let pos = first.get(3)?.parse::<u64>().ok()?;
            if chrom == "*" || pos == 0 {
                return None;
            }
            (chrom, pos, pos + 150)
        }
        Format::BigWig => (
            first.first()?.as_str(),
            first.get(1)?.parse::<u64>().ok()?.saturating_add(1),
            first.get(2)?.parse::<u64>().ok()?,
        ),
        _ => return None,
    };

    // Expand across up to the first few nearby features on the same chromosome,
    // capped at a comfortable 50 kb window, with a little padding on each side.
    let mut min_s = start.max(1);
    let mut max_e = end.max(min_s);
    for row in view.rows.iter().skip(1) {
        let Some((c, s, e)) = extract_row_coords(format, row) else {
            continue;
        };
        if !chrom_matches(c, chrom) {
            break;
        }
        if e.saturating_sub(min_s) > 50_000 {
            break;
        }
        min_s = min_s.min(s.max(1));
        max_e = max_e.max(e);
    }
    let span = (max_e.saturating_sub(min_s) + 1).max(200);
    let pad = (span / 5).max(100);
    Some(Region::new(
        chrom.to_string(),
        min_s.saturating_sub(pad).max(1),
        max_e.saturating_add(pad),
    ))
}

fn extract_row_coords(format: Format, row: &[String]) -> Option<(&str, u64, u64)> {
    match format {
        Format::Bed => Some((
            row.first()?.as_str(),
            row.get(1)?.parse::<u64>().ok()?.saturating_add(1),
            row.get(2)?.parse::<u64>().ok()?,
        )),
        Format::Gff => Some((
            row.first()?.as_str(),
            row.get(3)?.parse::<u64>().ok()?,
            row.get(4)?.parse::<u64>().ok()?,
        )),
        Format::Vcf => {
            let pos = row.get(1)?.parse::<u64>().ok()?;
            Some((row.first()?.as_str(), pos, pos))
        }
        Format::Sam | Format::Bam => {
            let c = row.get(2)?.as_str();
            let pos = row.get(3)?.parse::<u64>().ok()?;
            if c == "*" || pos == 0 {
                return None;
            }
            Some((c, pos, pos + 150))
        }
        Format::BigWig => Some((
            row.first()?.as_str(),
            row.get(1)?.parse::<u64>().ok()?.saturating_add(1),
            row.get(2)?.parse::<u64>().ok()?,
        )),
        _ => None,
    }
}

/// Load a genomic track for `region`, using native indexed queries when an
/// index is available and falling back to bounded scans otherwise.
pub fn load_track(path: &Path, format: Format, region: &Region) -> Result<TrackData, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let path_str = path.to_string_lossy();
    let query = region.query_string();

    match format {
        Format::BigWig => load_bigwig_track(path, &name, &path_str, region, &query),
        Format::Bam => load_bam_track(path, &name, &path_str, region, &query),
        Format::Bed => load_bed_track(path, &name, &path_str, region, &query),
        Format::Gff => load_gff_track(path, &name, &path_str, region, &query),
        Format::Vcf => load_vcf_track(path, &name, &path_str, region, &query),
        Format::Sam => load_sam_track(path, &name, region),
        _ => Err(format!("{} is not a genomic track format", format.label())),
    }
}

fn load_bigwig_track(
    path: &Path,
    name: &str,
    path_str: &str,
    region: &Region,
    query: &str,
) -> Result<TrackData, String> {
    let stream_res = bl_bio::bigwig::bigwig_stream(path_str, Some(query)).or_else(|err| {
        // Retry alternate chromosome spelling (chr1 <-> 1) if needed.
        for alt in bl_core::bio_core::chrom_names::other_spellings(&region.chrom) {
            let alt_q = format!("{alt}:{}-{}", region.start, region.end);
            if let Ok(val) = bl_bio::bigwig::bigwig_stream(path_str, Some(&alt_q)) {
                return Ok(val);
            }
        }
        Err(err)
    });

    let mut bins = vec![0.0f64; SIGNAL_BINS];
    let mut feature_count = 0usize;
    let mut note = None;

    match stream_res {
        Ok(Value::Stream(stream)) => {
            while let Some(Value::Record(rec)) = stream.next() {
                let start = rec_u64(&rec, "start").map(|s| s + 1).unwrap_or(region.start);
                let end = rec_u64(&rec, "end").unwrap_or(start);
                let val = rec_f64(&rec, "value").unwrap_or(0.0);
                if end < region.start || start > region.end {
                    continue;
                }
                feature_count += 1;
                accumulate_signal(&mut bins, region, start, end, val);
            }
        }
        Ok(_) => return Err("bigWig reader did not return a stream".to_string()),
        Err(err) => {
            note = Some(err.to_string());
        }
    }

    let max_value = bins.iter().copied().fold(0.0f64, f64::max);
    Ok(TrackData {
        path: path.to_path_buf(),
        name: name.to_string(),
        format: Format::BigWig,
        indexed: true,
        feature_count,
        truncated: false,
        note,
        content: TrackContent::Signal { bins, max_value },
    })
}

fn load_bam_track(
    path: &Path,
    name: &str,
    path_str: &str,
    region: &Region,
    query: &str,
) -> Result<TrackData, String> {
    let (stream, indexed, note) = match try_indexed_stream(
        |q| bl_bio::region::bam_region_stream(path_str, q),
        region,
        query,
    ) {
        Some(stream) => (stream, true, None),
        None => {
            let val = bl_bio::io::read_bam_stream(path_str)
                .map_err(|e| format!("Cannot read BAM: {e}"))?;
            let Value::Stream(stream) = val else {
                return Err("BAM reader did not return a stream".to_string());
            };
            (
                stream,
                false,
                Some("Unindexed BAM (showing first 100k reads scan)".to_string()),
            )
        }
    };

    let mut reads = Vec::new();
    let mut coverage = vec![0u32; SIGNAL_BINS];
    let mut truncated = false;
    let mut scanned = 0usize;

    while let Some(Value::Record(rec)) = stream.next() {
        scanned += 1;
        if !indexed && scanned > viewer::MAX_ROWS {
            truncated = true;
            break;
        }
        let rname = rec_str(&rec, "rname").unwrap_or_default();
        if !chrom_matches(&rname, &region.chrom) {
            continue;
        }
        let pos = rec_u64(&rec, "pos").unwrap_or(0);
        if pos == 0 {
            continue;
        }
        let cigar = rec_str(&rec, "cigar").unwrap_or_default();
        let ref_len = cigar_ref_len(&cigar).max(1);
        let end = pos + ref_len - 1;
        if end < region.start || pos > region.end {
            continue;
        }
        accumulate_coverage(&mut coverage, region, pos, end);
        if reads.len() < MAX_TRACK_FEATURES {
            let flag = rec_u64(&rec, "flag").unwrap_or(0);
            reads.push(ReadFeature {
                start: pos,
                end,
                qname: rec_str(&rec, "qname").unwrap_or_default(),
                mapq: rec_u64(&rec, "mapq").unwrap_or(0).min(255) as u8,
                reverse_strand: (flag & 0x10) != 0,
                lane: 0,
            });
        } else {
            truncated = true;
        }
    }

    let feature_count = reads.len();
    let lanes = pack_reads(&mut reads);
    let max_depth = coverage.iter().copied().max().unwrap_or(0);
    Ok(TrackData {
        path: path.to_path_buf(),
        name: name.to_string(),
        format: Format::Bam,
        indexed,
        feature_count,
        truncated,
        note,
        content: TrackContent::Alignments {
            reads,
            lanes,
            coverage,
            max_depth,
        },
    })
}

fn load_sam_track(path: &Path, name: &str, region: &Region) -> Result<TrackData, String> {
    let loaded = viewer::load(path, Format::Sam)?;
    let mut reads = Vec::new();
    let mut coverage = vec![0u32; SIGNAL_BINS];
    let mut truncated = loaded.truncated;

    for row in &loaded.view.rows {
        let Some(rname) = row.get(2) else { continue };
        if !chrom_matches(rname, &region.chrom) {
            continue;
        }
        let Ok(pos) = row.get(3).map(String::as_str).unwrap_or("").parse::<u64>() else {
            continue;
        };
        if pos == 0 {
            continue;
        }
        let cigar = row.get(5).map(String::as_str).unwrap_or("");
        let ref_len = cigar_ref_len(cigar).max(1);
        let end = pos + ref_len - 1;
        if end < region.start || pos > region.end {
            continue;
        }
        accumulate_coverage(&mut coverage, region, pos, end);
        if reads.len() < MAX_TRACK_FEATURES {
            let flag = row
                .get(1)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let mapq = row.get(4).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
            reads.push(ReadFeature {
                start: pos,
                end,
                qname: row.first().cloned().unwrap_or_default(),
                mapq,
                reverse_strand: (flag & 0x10) != 0,
                lane: 0,
            });
        } else {
            truncated = true;
        }
    }

    let feature_count = reads.len();
    let lanes = pack_reads(&mut reads);
    let max_depth = coverage.iter().copied().max().unwrap_or(0);
    Ok(TrackData {
        path: path.to_path_buf(),
        name: name.to_string(),
        format: Format::Sam,
        indexed: false,
        feature_count,
        truncated,
        note: None,
        content: TrackContent::Alignments {
            reads,
            lanes,
            coverage,
            max_depth,
        },
    })
}

fn load_bed_track(
    path: &Path,
    name: &str,
    path_str: &str,
    region: &Region,
    query: &str,
) -> Result<TrackData, String> {
    let mut features = Vec::new();
    let mut truncated = false;
    let indexed;

    if let Some(stream) = try_indexed_stream(
        |q| bl_bio::region::bed_region_stream(path_str, q),
        region,
        query,
    ) {
        indexed = true;
        while let Some(Value::Record(rec)) = stream.next() {
            let start = rec_u64(&rec, "start").map(|s| s + 1).unwrap_or(0);
            let end = rec_u64(&rec, "end").unwrap_or(start);
            if start == 0 || end < region.start || start > region.end {
                continue;
            }
            if features.len() >= MAX_TRACK_FEATURES {
                truncated = true;
                break;
            }
            let label = rec_str(&rec, "name").unwrap_or_default();
            let reverse_strand = rec_str(&rec, "strand").as_deref() == Some("-");
            features.push(IntervalFeature {
                start,
                end,
                label,
                reverse_strand,
                lane: 0,
            });
        }
    } else {
        indexed = false;
        let loaded = viewer::load(path, Format::Bed)?;
        truncated = loaded.truncated;
        for row in &loaded.view.rows {
            let Some(chrom) = row.first() else { continue };
            if !chrom_matches(chrom, &region.chrom) {
                continue;
            }
            let Ok(start0) = row.get(1).map(String::as_str).unwrap_or("").parse::<u64>() else {
                continue;
            };
            let Ok(end) = row.get(2).map(String::as_str).unwrap_or("").parse::<u64>() else {
                continue;
            };
            let start = start0 + 1;
            if end < region.start || start > region.end {
                continue;
            }
            if features.len() >= MAX_TRACK_FEATURES {
                truncated = true;
                break;
            }
            features.push(IntervalFeature {
                start,
                end,
                label: row.get(3).cloned().unwrap_or_default(),
                reverse_strand: row.get(5).map(String::as_str) == Some("-"),
                lane: 0,
            });
        }
    }

    let feature_count = features.len();
    let lanes = pack_intervals(&mut features);
    Ok(TrackData {
        path: path.to_path_buf(),
        name: name.to_string(),
        format: Format::Bed,
        indexed,
        feature_count,
        truncated,
        note: None,
        content: TrackContent::Intervals { features, lanes },
    })
}

fn load_gff_track(
    path: &Path,
    name: &str,
    path_str: &str,
    region: &Region,
    query: &str,
) -> Result<TrackData, String> {
    let mut features = Vec::new();
    let mut truncated = false;
    let indexed;

    if let Some(stream) = try_indexed_stream(
        |q| bl_bio::region::gff_region_stream(path_str, q),
        region,
        query,
    ) {
        indexed = true;
        while let Some(Value::Record(rec)) = stream.next() {
            let start = rec_u64(&rec, "start").unwrap_or(0);
            let end = rec_u64(&rec, "end").unwrap_or(start);
            if start == 0 || end < region.start || start > region.end {
                continue;
            }
            if features.len() >= MAX_TRACK_FEATURES {
                truncated = true;
                break;
            }
            let kind = rec_str(&rec, "type").unwrap_or_default();
            let attrs = rec_str(&rec, "attributes").unwrap_or_default();
            let label = gff_label(&kind, &attrs);
            let reverse_strand = rec_str(&rec, "strand").as_deref() == Some("-");
            features.push(IntervalFeature {
                start,
                end,
                label,
                reverse_strand,
                lane: 0,
            });
        }
    } else {
        indexed = false;
        let loaded = viewer::load(path, Format::Gff)?;
        truncated = loaded.truncated;
        for row in &loaded.view.rows {
            let Some(chrom) = row.first() else { continue };
            if !chrom_matches(chrom, &region.chrom) {
                continue;
            }
            let Ok(start) = row.get(3).map(String::as_str).unwrap_or("").parse::<u64>() else {
                continue;
            };
            let Ok(end) = row.get(4).map(String::as_str).unwrap_or("").parse::<u64>() else {
                continue;
            };
            if end < region.start || start > region.end {
                continue;
            }
            if features.len() >= MAX_TRACK_FEATURES {
                truncated = true;
                break;
            }
            let kind = row.get(2).map(String::as_str).unwrap_or("");
            let attrs = row.get(8).map(String::as_str).unwrap_or("");
            features.push(IntervalFeature {
                start,
                end,
                label: gff_label(kind, attrs),
                reverse_strand: row.get(6).map(String::as_str) == Some("-"),
                lane: 0,
            });
        }
    }

    let feature_count = features.len();
    let lanes = pack_intervals(&mut features);
    Ok(TrackData {
        path: path.to_path_buf(),
        name: name.to_string(),
        format: Format::Gff,
        indexed,
        feature_count,
        truncated,
        note: None,
        content: TrackContent::Intervals { features, lanes },
    })
}

fn load_vcf_track(
    path: &Path,
    name: &str,
    path_str: &str,
    region: &Region,
    query: &str,
) -> Result<TrackData, String> {
    let mut variants = Vec::new();
    let mut truncated = false;
    let indexed;

    if let Some(stream) = try_indexed_stream(
        |q| bl_bio::region::vcf_region_stream(path_str, q),
        region,
        query,
    ) {
        indexed = true;
        while let Some(Value::Record(rec)) = stream.next() {
            let pos = rec_u64(&rec, "pos").unwrap_or(0);
            if pos < region.start || pos > region.end {
                continue;
            }
            if variants.len() >= MAX_TRACK_FEATURES {
                truncated = true;
                break;
            }
            let filter = rec_str(&rec, "filter").unwrap_or_default();
            let passed = filter.is_empty() || filter == "." || filter.eq_ignore_ascii_case("PASS");
            variants.push(VariantFeature {
                pos,
                ref_allele: rec_str(&rec, "ref").unwrap_or_default(),
                alt_allele: rec_str(&rec, "alt").unwrap_or_default(),
                qual: rec_str(&rec, "qual").unwrap_or_default(),
                passed,
            });
        }
    } else {
        indexed = false;
        let loaded = viewer::load(path, Format::Vcf)?;
        truncated = loaded.truncated;
        for row in &loaded.view.rows {
            let Some(chrom) = row.first() else { continue };
            if !chrom_matches(chrom, &region.chrom) {
                continue;
            }
            let Ok(pos) = row.get(1).map(String::as_str).unwrap_or("").parse::<u64>() else {
                continue;
            };
            if pos < region.start || pos > region.end {
                continue;
            }
            if variants.len() >= MAX_TRACK_FEATURES {
                truncated = true;
                break;
            }
            let filter = row.get(6).map(String::as_str).unwrap_or("");
            let passed = filter.is_empty() || filter == "." || filter.eq_ignore_ascii_case("PASS");
            variants.push(VariantFeature {
                pos,
                ref_allele: row.get(3).cloned().unwrap_or_default(),
                alt_allele: row.get(4).cloned().unwrap_or_default(),
                qual: row.get(5).cloned().unwrap_or_default(),
                passed,
            });
        }
    }

    let feature_count = variants.len();
    Ok(TrackData {
        path: path.to_path_buf(),
        name: name.to_string(),
        format: Format::Vcf,
        indexed,
        feature_count,
        truncated,
        note: None,
        content: TrackContent::Variants { variants },
    })
}

fn try_indexed_stream<F>(
    query_fn: F,
    region: &Region,
    query: &str,
) -> Option<bl_core::value::StreamValue>
where
    F: Fn(&str) -> bl_core::error::Result<Value>,
{
    if let Ok(Value::Stream(stream)) = query_fn(query) {
        return Some(stream);
    }
    for alt in bl_core::bio_core::chrom_names::other_spellings(&region.chrom) {
        let alt_q = format!("{alt}:{}-{}", region.start, region.end);
        if let Ok(Value::Stream(stream)) = query_fn(&alt_q) {
            return Some(stream);
        }
    }
    None
}

/// Match chromosome names across `chr1` vs `1` / `chrM` vs `MT` spellings.
pub fn chrom_matches(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    bl_core::bio_core::chrom_names::other_spellings(b)
        .iter()
        .any(|alt| a.eq_ignore_ascii_case(alt))
}

fn rec_u64(rec: &bl_core::value::RecordMap, key: &str) -> Option<u64> {
    match rec.get(key)? {
        Value::Int(n) if *n >= 0 => Some(*n as u64),
        Value::Float(f) if *f >= 0.0 && f.is_finite() => Some(*f as u64),
        Value::Str(s) => s.parse::<u64>().ok(),
        _ => None,
    }
}

fn rec_f64(rec: &bl_core::value::RecordMap, key: &str) -> Option<f64> {
    match rec.get(key)? {
        Value::Float(f) if f.is_finite() => Some(*f),
        Value::Int(n) => Some(*n as f64),
        Value::Str(s) => s.parse::<f64>().ok().filter(|f| f.is_finite()),
        _ => None,
    }
}

fn rec_str(rec: &bl_core::value::RecordMap, key: &str) -> Option<String> {
    match rec.get(key)? {
        Value::Str(s) => Some(s.clone()),
        Value::Nil => None,
        other => Some(other.to_string()),
    }
}

fn gff_label(kind: &str, attrs: &str) -> String {
    for part in attrs.split(';') {
        let trimmed = part.trim();
        for key in ["Name=", "gene_name=", "ID=", "gene_id="] {
            if let Some(val) = trimmed.strip_prefix(key) {
                let clean = val.trim_matches('"');
                if !clean.is_empty() {
                    return if kind.is_empty() {
                        clean.to_string()
                    } else {
                        format!("{clean} ({kind})")
                    };
                }
            }
        }
    }
    kind.to_string()
}

/// Reference span consumed by a SAM/BAM CIGAR string (`M`, `D`, `N`, `=`, `X`).
pub fn cigar_ref_len(cigar: &str) -> u64 {
    let mut total = 0u64;
    let mut num = 0u64;
    for byte in cigar.bytes() {
        if byte.is_ascii_digit() {
            num = num.saturating_mul(10).saturating_add((byte - b'0') as u64);
        } else {
            if matches!(byte, b'M' | b'D' | b'N' | b'=' | b'X') {
                total = total.saturating_add(num);
            }
            num = 0;
        }
    }
    total
}

fn accumulate_coverage(bins: &mut [u32], region: &Region, start: u64, end: u64) {
    let (b0, b1) = bin_range(bins.len(), region, start, end);
    for bin in &mut bins[b0..=b1] {
        *bin = bin.saturating_add(1);
    }
}

fn accumulate_signal(bins: &mut [f64], region: &Region, start: u64, end: u64, value: f64) {
    let (b0, b1) = bin_range(bins.len(), region, start, end);
    for bin in &mut bins[b0..=b1] {
        if value > *bin {
            *bin = value;
        }
    }
}

fn bin_range(n_bins: usize, region: &Region, start: u64, end: u64) -> (usize, usize) {
    let span = region.span().max(1) as f64;
    let s = start.clamp(region.start, region.end);
    let e = end.clamp(region.start, region.end);
    let b0 = (((s - region.start) as f64 / span) * n_bins as f64).floor() as usize;
    let b1 = (((e - region.start) as f64 / span) * n_bins as f64).floor() as usize;
    (b0.min(n_bins - 1), b1.min(n_bins - 1))
}

/// Greedy non-overlapping lane packer for interval features.
fn pack_intervals(features: &mut [IntervalFeature]) -> usize {
    features.sort_by_key(|f| (f.start, f.end));
    let mut lane_ends: Vec<u64> = Vec::new();
    for feat in features.iter_mut() {
        if let Some(lane) = lane_ends.iter().position(|&end| end < feat.start) {
            feat.lane = lane;
            lane_ends[lane] = feat.end;
        } else if lane_ends.len() < MAX_LANES {
            feat.lane = lane_ends.len();
            lane_ends.push(feat.end);
        } else {
            let lane = lane_ends
                .iter()
                .enumerate()
                .min_by_key(|&(_, &end)| end)
                .map(|(i, _)| i)
                .unwrap_or(0);
            feat.lane = lane;
            lane_ends[lane] = lane_ends[lane].max(feat.end);
        }
    }
    lane_ends.len().max(1)
}

/// Greedy non-overlapping lane packer for alignment reads.
fn pack_reads(reads: &mut [ReadFeature]) -> usize {
    reads.sort_by_key(|r| (r.start, r.end));
    let mut lane_ends: Vec<u64> = Vec::new();
    for read in reads.iter_mut() {
        if let Some(lane) = lane_ends.iter().position(|&end| end < read.start) {
            read.lane = lane;
            lane_ends[lane] = read.end;
        } else if lane_ends.len() < MAX_LANES {
            read.lane = lane_ends.len();
            lane_ends.push(read.end);
        } else {
            let lane = lane_ends
                .iter()
                .enumerate()
                .min_by_key(|&(_, &end)| end)
                .map(|(i, _)| i)
                .unwrap_or(0);
            read.lane = lane;
            lane_ends[lane] = lane_ends[lane].max(read.end);
        }
    }
    lane_ends.len().max(1)
}

/// Five evenly spaced coordinate tick labels across `region`.
pub fn ruler_ticks(region: &Region) -> Vec<String> {
    let steps = 4usize;
    let span = region.end.saturating_sub(region.start);
    (0..=steps)
        .map(|i| {
            let pos = region.start + (span * i as u64) / steps as u64;
            group_thousands(pos as usize)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_navigates_and_projects_genomic_regions() {
        let r = Region::parse("chr17:7,661,779-7,687,538").unwrap();
        assert_eq!(r.chrom, "chr17");
        assert_eq!(r.start, 7_661_779);
        assert_eq!(r.end, 7_687_538);
        assert_eq!(r.span(), 25_760);
        assert_eq!(r.span_label(), "25.8 kb");

        let zoomed_in = r.zoom_in();
        assert!(zoomed_in.span() < r.span());
        let zoomed_out = r.zoom_out();
        assert!(zoomed_out.span() > r.span());

        let right = r.pan_right();
        assert!(right.start > r.start);
        let left = right.pan_left();
        assert!(left.start < right.start);

        let (left_f, width_f) = r.project(7_661_779, 7_687_538);
        assert!(left_f.abs() < 1e-4);
        assert!((width_f - 1.0).abs() < 1e-4);

        let point = Region::parse("chr1:1000").unwrap();
        assert_eq!((point.start, point.end), (500, 1500));
        assert!(Region::parse("chr1:200-100").is_err());
    }

    #[test]
    fn cigar_ref_length_counts_reference_consuming_ops_only() {
        assert_eq!(cigar_ref_len("50M"), 50);
        assert_eq!(cigar_ref_len("10S20M5I3D15=2X4H"), 40);
        assert_eq!(cigar_ref_len("*"), 0);
    }

    #[test]
    fn packs_overlapping_intervals_into_separate_lanes() {
        let mut features = vec![
            IntervalFeature {
                start: 10,
                end: 50,
                label: "a".into(),
                reverse_strand: false,
                lane: 0,
            },
            IntervalFeature {
                start: 30,
                end: 80,
                label: "b".into(),
                reverse_strand: false,
                lane: 0,
            },
            IntervalFeature {
                start: 60,
                end: 90,
                label: "c".into(),
                reverse_strand: false,
                lane: 0,
            },
        ];
        let lanes = pack_intervals(&mut features);
        assert_eq!(lanes, 2);
        assert_eq!(features[0].lane, 0);
        assert_eq!(features[1].lane, 1);
        assert_eq!(features[2].lane, 0);
    }

    #[test]
    fn loads_sample_bed_gff_vcf_and_sam_tracks_in_detected_region() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/examples/sample-data");
        for (file, format) in [
            ("chip_peaks.bed", Format::Bed),
            ("annotations.gff", Format::Gff),
            ("calls.vcf", Format::Vcf),
            ("data.sam", Format::Sam),
        ] {
            let path = samples.join(file);
            let region = detect_initial_region(&path, format)
                .unwrap_or_else(|| panic!("no initial region for {file}"));
            let track = load_track(&path, format, &region)
                .unwrap_or_else(|e| panic!("load_track failed for {file}: {e}"));
            assert!(
                track.feature_count > 0,
                "{file} had 0 features in detected region {}",
                region.format()
            );
        }
    }
}
