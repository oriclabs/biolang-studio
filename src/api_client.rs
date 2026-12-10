//! Interactive Bio API Client & Raw HTTP builder for BioLang Studio.
//!
//! Covers BioLang's built-in bioinformatics database clients (`bl-apis`) plus
//! raw `http_get` / `http_post` requests, generating clean BioLang code that
//! runs directly in the Studio session or inserts into the active script.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Text,
    Int,
    StringList,
}

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub default: &'static str,
    pub kind: ParamKind,
    pub optional: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct BioEndpoint {
    pub service: &'static str,
    pub builtin: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub default_var: &'static str,
    pub params: &'static [ParamSpec],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

impl HttpMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Get => Self::Post,
            Self::Post => Self::Get,
        }
    }
}

pub const SERVICES: &[&str] = &[
    "Ensembl",
    "NCBI",
    "UniProt",
    "ClinVar",
    "gnomAD & GTEx",
    "Pathways & GO",
    "Cancer & Targets",
    "PDB & GEO",
    "Tools & UCSC",
];

pub const ENDPOINTS: &[BioEndpoint] = &[
    // Ensembl
    BioEndpoint {
        service: "Ensembl",
        builtin: "ensembl_symbol",
        title: "Gene by Symbol",
        description: "Look up an Ensembl gene record by species and HGNC symbol.",
        default_var: "gene",
        params: &[
            ParamSpec { name: "species", label: "Species", default: "human", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "symbol", label: "Gene symbol", default: "TP53", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "Ensembl",
        builtin: "ensembl_gene",
        title: "Gene by Ensembl ID",
        description: "Fetch Ensembl gene coordinates, biotype, and canonical transcript.",
        default_var: "gene",
        params: &[
            ParamSpec { name: "id", label: "Ensembl ID", default: "ENSG00000141510", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "Ensembl",
        builtin: "ensembl_sequence",
        title: "Sequence by ID",
        description: "Fetch genomic, cds, cdna, or protein sequence for an Ensembl ID.",
        default_var: "seq",
        params: &[
            ParamSpec { name: "id", label: "Ensembl ID", default: "ENST00000269305", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "type", label: "Type (genomic|cds|cdna|protein)", default: "cds", kind: ParamKind::Text, optional: true },
        ],
    },
    BioEndpoint {
        service: "Ensembl",
        builtin: "ensembl_vep",
        title: "Variant Effect Predictor",
        description: "Annotate a variant consequence via Ensembl VEP (HGVS notation).",
        default_var: "vep",
        params: &[
            ParamSpec { name: "hgvs", label: "HGVS / rsID", default: "9:g.22125504G>C", kind: ParamKind::Text, optional: false },
        ],
    },
    // NCBI
    BioEndpoint {
        service: "NCBI",
        builtin: "ncbi_gene",
        title: "NCBI Gene Lookup",
        description: "Search NCBI Gene by symbol and organism.",
        default_var: "ncbi_genes",
        params: &[
            ParamSpec { name: "symbol", label: "Gene symbol", default: "BRCA1", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "organism", label: "Organism", default: "human", kind: ParamKind::Text, optional: true },
        ],
    },
    BioEndpoint {
        service: "NCBI",
        builtin: "pubmed_search",
        title: "PubMed Search",
        description: "Search PubMed literature and return PMIDs and summaries.",
        default_var: "papers",
        params: &[
            ParamSpec { name: "query", label: "Query", default: "CRISPR base editing", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "NCBI",
        builtin: "datasets_gene",
        title: "NCBI Datasets Gene",
        description: "Structured gene report from NCBI Datasets v2.",
        default_var: "ds_gene",
        params: &[
            ParamSpec { name: "symbol", label: "Gene symbol", default: "TP53", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "taxon", label: "Taxon", default: "human", kind: ParamKind::Text, optional: true },
        ],
    },
    // UniProt
    BioEndpoint {
        service: "UniProt",
        builtin: "uniprot_entry",
        title: "Protein Entry",
        description: "Fetch curated UniProtKB protein entry by accession.",
        default_var: "protein",
        params: &[
            ParamSpec { name: "accession", label: "Accession", default: "P04637", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "UniProt",
        builtin: "uniprot_search",
        title: "UniProt Search",
        description: "Query UniProtKB entries with search syntax.",
        default_var: "proteins",
        params: &[
            ParamSpec { name: "query", label: "Query", default: "gene:TP53 AND organism_id:9606", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "UniProt",
        builtin: "uniprot_features",
        title: "Protein Features",
        description: "Domains, active sites, and binding regions for a UniProt accession.",
        default_var: "features",
        params: &[
            ParamSpec { name: "accession", label: "Accession", default: "P04637", kind: ParamKind::Text, optional: false },
        ],
    },
    // ClinVar
    BioEndpoint {
        service: "ClinVar",
        builtin: "clinvar_pathogenic",
        title: "Pathogenic Variants",
        description: "Fetch pathogenic ClinVar variants for a gene symbol.",
        default_var: "variants",
        params: &[
            ParamSpec { name: "gene", label: "Gene symbol", default: "BRCA1", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "15", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "ClinVar",
        builtin: "clinvar_gene",
        title: "All Gene Variants",
        description: "List ClinVar submissions associated with a gene.",
        default_var: "cv_gene",
        params: &[
            ParamSpec { name: "gene", label: "Gene symbol", default: "TP53", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "15", kind: ParamKind::Int, optional: true },
        ],
    },
    // gnomAD & GTEx
    BioEndpoint {
        service: "gnomAD & GTEx",
        builtin: "gnomad_gene",
        title: "gnomAD Gene Constraint",
        description: "Fetch gnomAD gene constraint scores (pLI, LOEUF, missense Z).",
        default_var: "constraint",
        params: &[
            ParamSpec { name: "symbol", label: "Gene symbol", default: "TP53", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "gnomAD & GTEx",
        builtin: "gtex_top_tissues",
        title: "GTEx Top Tissues",
        description: "Top expressed tissues (median TPM) for a gene in GTEx.",
        default_var: "tissues",
        params: &[
            ParamSpec { name: "gene", label: "Gene / Ensembl ID", default: "TP53", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Top N tissues", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "gnomAD & GTEx",
        builtin: "gtex_tissues",
        title: "GTEx Tissue Catalog",
        description: "List all available GTEx tissue site details.",
        default_var: "gtex_all",
        params: &[],
    },
    // Pathways & GO
    BioEndpoint {
        service: "Pathways & GO",
        builtin: "kegg_find",
        title: "KEGG Search",
        description: "Search KEGG pathways, genes, compounds, or drugs.",
        default_var: "kegg_hits",
        params: &[
            ParamSpec { name: "db", label: "Database (pathway|genes|compound|drug)", default: "pathway", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "query", label: "Query", default: "p53 signaling", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "Pathways & GO",
        builtin: "reactome_search",
        title: "Reactome Search",
        description: "Search Reactome biological pathways and reactions.",
        default_var: "pathways",
        params: &[
            ParamSpec { name: "query", label: "Query", default: "TP53 apoptosis", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "Pathways & GO",
        builtin: "go_term",
        title: "Gene Ontology Term",
        description: "Inspect a GO term definition, namespace, and synonyms.",
        default_var: "term",
        params: &[
            ParamSpec { name: "go_id", label: "GO ID", default: "GO:0006915", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "Pathways & GO",
        builtin: "string_network",
        title: "STRING Interactions",
        description: "Protein-protein interaction network from STRING DB.",
        default_var: "ppi",
        params: &[
            ParamSpec { name: "genes", label: "Genes (comma-separated)", default: "TP53, MDM2, CDKN1A, BRCA1", kind: ParamKind::StringList, optional: false },
            ParamSpec { name: "species", label: "NCBI Taxon ID", default: "9606", kind: ParamKind::Int, optional: false },
        ],
    },
    // Cancer & Targets
    BioEndpoint {
        service: "Cancer & Targets",
        builtin: "ot_associations",
        title: "Open Targets Diseases",
        description: "Disease associations for an Ensembl target gene.",
        default_var: "diseases",
        params: &[
            ParamSpec { name: "ensembl_id", label: "Ensembl Gene ID", default: "ENSG00000141510", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "Cancer & Targets",
        builtin: "cbio_studies",
        title: "cBioPortal Studies",
        description: "Search cancer genomics cohorts in cBioPortal.",
        default_var: "studies",
        params: &[
            ParamSpec { name: "keyword", label: "Keyword", default: "breast", kind: ParamKind::Text, optional: true },
        ],
    },
    // PDB & GEO
    BioEndpoint {
        service: "PDB & GEO",
        builtin: "pdb_entry",
        title: "RCSB PDB Structure",
        description: "Metadata, resolution, and chains for a PDB structure ID.",
        default_var: "pdb",
        params: &[
            ParamSpec { name: "pdb_id", label: "PDB ID", default: "1TUP", kind: ParamKind::Text, optional: false },
        ],
    },
    BioEndpoint {
        service: "PDB & GEO",
        builtin: "geo_search",
        title: "GEO Dataset Search",
        description: "Search NCBI Gene Expression Omnibus series (GSE).",
        default_var: "geo_hits",
        params: &[
            ParamSpec { name: "query", label: "Query", default: "single cell melanoma", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    // Tools & UCSC
    BioEndpoint {
        service: "Tools & UCSC",
        builtin: "ucsc_sequence",
        title: "UCSC Genome Sequence",
        description: "Fetch reference DNA sequence for a genomic coordinate slice.",
        default_var: "region_seq",
        params: &[
            ParamSpec { name: "genome", label: "Genome", default: "hg38", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "chrom", label: "Chromosome", default: "chr17", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "start", label: "Start (0-based)", default: "7668400", kind: ParamKind::Int, optional: false },
            ParamSpec { name: "end", label: "End", default: "7668500", kind: ParamKind::Int, optional: false },
        ],
    },
    BioEndpoint {
        service: "Tools & UCSC",
        builtin: "biocontainers_search",
        title: "BioContainers Search",
        description: "Find containerized bioinformatics tools on Quay/BioContainers.",
        default_var: "containers",
        params: &[
            ParamSpec { name: "query", label: "Tool name", default: "samtools", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "Tools & UCSC",
        builtin: "nfcore_search",
        title: "nf-core Pipelines",
        description: "Search curated Nextflow nf-core analysis pipelines.",
        default_var: "pipelines",
        params: &[
            ParamSpec { name: "query", label: "Keyword", default: "rnaseq", kind: ParamKind::Text, optional: false },
            ParamSpec { name: "limit", label: "Max results", default: "10", kind: ParamKind::Int, optional: true },
        ],
    },
    BioEndpoint {
        service: "Tools & UCSC",
        builtin: "api_endpoints",
        title: "Configured Endpoints",
        description: "Inspect active base URLs resolved from env vars and ~/.biolang/apis.yaml.",
        default_var: "endpoints",
        params: &[],
    },
];

pub fn endpoints_for(service: &str) -> Vec<(usize, &'static BioEndpoint)> {
    ENDPOINTS
        .iter()
        .enumerate()
        .filter(|(_, ep)| ep.service == service)
        .collect()
}

/// Build an executable BioLang expression (with optional `let <var> = ...`
/// binding) for `endpoint` using `values`.
pub fn build_bio_code(endpoint: &BioEndpoint, values: &[String], assign_var: &str) -> String {
    let mut rendered: Vec<Option<String>> = Vec::with_capacity(endpoint.params.len());
    for (ix, spec) in endpoint.params.iter().enumerate() {
        let raw = values
            .get(ix)
            .map(String::as_str)
            .unwrap_or(spec.default)
            .trim();
        if raw.is_empty() && spec.optional {
            rendered.push(None);
            continue;
        }
        let val = match spec.kind {
            ParamKind::Text => quote_str(raw),
            ParamKind::Int => {
                if raw.parse::<i64>().is_ok() {
                    raw.to_string()
                } else {
                    "10".to_string()
                }
            }
            ParamKind::StringList => {
                let items: Vec<String> = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(quote_str)
                    .collect();
                format!("[{}]", items.join(", "))
            }
        };
        rendered.push(Some(val));
    }
    // Trim trailing omitted optional parameters.
    while matches!(rendered.last(), Some(None)) {
        rendered.pop();
    }
    let args: Vec<String> = rendered
        .into_iter()
        .map(|arg| arg.unwrap_or_else(|| "nil".to_string()))
        .collect();
    let call = format!("{}({})", endpoint.builtin, args.join(", "));
    wrap_assignment(assign_var, &call)
}

/// Build an executable `http_get(...)` or `http_post(...)` BioLang call.
pub fn build_http_code(
    method: HttpMethod,
    url: &str,
    headers_text: &str,
    body_text: &str,
    assign_var: &str,
) -> String {
    let url = url.trim();
    let headers = parse_headers_record(headers_text);
    let call = match method {
        HttpMethod::Get => match headers {
            Some(hdr) => format!("http_get({}, {hdr})", quote_str(url)),
            None => format!("http_get({})", quote_str(url)),
        },
        HttpMethod::Post => {
            let body = quote_str(body_text.trim());
            match headers {
                Some(hdr) => format!("http_post({}, {body}, {hdr})", quote_str(url)),
                None => format!("http_post({}, {body})", quote_str(url)),
            }
        }
    };
    wrap_assignment(assign_var, &call)
}

fn wrap_assignment(assign_var: &str, call: &str) -> String {
    let var = sanitize_var(assign_var);
    if var.is_empty() {
        call.to_string()
    } else {
        format!("let {var} = {call}\n{var}")
    }
}

fn sanitize_var(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (i, ch) in trimmed.chars().enumerate() {
        let valid = if i == 0 {
            ch.is_ascii_alphabetic() || ch == '_'
        } else {
            ch.is_ascii_alphanumeric() || ch == '_'
        };
        if valid {
            out.push(ch);
        }
    }
    out
}

fn parse_headers_record(text: &str) -> Option<String> {
    let mut pairs = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if !k.is_empty() {
                pairs.push(format!("{}: {}", quote_str(k), quote_str(v)));
            }
        }
    }
    if pairs.is_empty() {
        None
    } else {
        Some(format!("{{{}}}", pairs.join(", ")))
    }
}

fn quote_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Build an executable `http_get(...)` or `http_post(...)` BioLang call from
/// structured `(key, value)` header rows.
pub fn build_http_code_from_pairs(
    method: HttpMethod,
    url: &str,
    headers: &[(String, String)],
    body_text: &str,
    assign_var: &str,
) -> String {
    let lines: String = headers
        .iter()
        .filter(|(k, _)| !k.trim().is_empty())
        .map(|(k, v)| format!("{}: {}", k.trim(), v.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    build_http_code(method, url, &lines, body_text, assign_var)
}

/// Format raw API response output for the Postman-style "Pretty" tab.
/// Pretty-prints valid JSON; otherwise returns trimmed structured output.
pub fn pretty_format_response(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Ok(pretty) = serde_json::to_string_pretty(&json) {
            return pretty;
        }
    }
    trimmed.to_string()
}

/// Format payload byte length for the Postman-style response status bar.
pub fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Safe environment summary (never exposes key values).
pub fn env_status_line() -> String {
    let cache = match std::env::var("BIOLANG_API_CACHE") {
        Ok(v) if matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no") => {
            "OFF"
        }
        _ => "ON (24h)",
    };
    let ncbi = if std::env::var("NCBI_API_KEY").is_ok_and(|v| !v.is_empty()) {
        "key set (10 req/s)"
    } else {
        "no key (3 req/s)"
    };
    let cosmic = if std::env::var("COSMIC_API_KEY").is_ok_and(|v| !v.is_empty()) {
        "set"
    } else {
        "unset"
    };
    format!("Cache: {cache} · NCBI: {ncbi} · COSMIC: {cosmic}")
}

/// Remove cached `bl-apis` response files from the disk cache directory.
pub fn clear_disk_cache() -> std::io::Result<usize> {
    let dir = if let Ok(val) = std::env::var("BIOLANG_API_CACHE_DIR") {
        if !val.trim().is_empty() {
            std::path::PathBuf::from(val)
        } else {
            default_cache_dir()
        }
    } else {
        default_cache_dir()
    };
    if !dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("cache")
            && std::fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

fn default_cache_dir() -> std::path::PathBuf {
    if let Ok(val) = std::env::var("BIOLANG_CONFIG_DIR") {
        if !val.trim().is_empty() {
            return std::path::PathBuf::from(val).join("cache").join("apis");
        }
    }
    dirs::home_dir()
        .unwrap_or_default()
        .join(".biolang")
        .join("cache")
        .join("apis")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parses(code: &str) {
        let tokens = bl_lexer::Lexer::new(code).tokenize().expect(code);
        bl_parser::Parser::new(tokens).parse().expect(code);
    }

    #[test]
    fn every_catalog_endpoint_generates_valid_biolang() {
        for ep in ENDPOINTS {
            let defaults: Vec<String> = ep.params.iter().map(|p| p.default.to_string()).collect();
            let code = build_bio_code(ep, &defaults, ep.default_var);
            parses(&code);
            assert!(code.contains(ep.builtin), "{code}");
        }
    }

    #[test]
    fn raw_http_get_and_post_generate_valid_biolang() {
        let get_code = build_http_code(
            HttpMethod::Get,
            "https://rest.ensembl.org/info/ping?content-type=application/json",
            "Accept: application/json\n# ignored comment",
            "",
            "resp",
        );
        parses(&get_code);
        assert!(get_code.contains("http_get("));
        assert!(get_code.contains("\"Accept\": \"application/json\""));

        let post_code = build_http_code(
            HttpMethod::Post,
            "https://api.example.org/v1/query",
            "Content-Type: application/json",
            r#"{"gene":"TP53"}"#,
            "",
        );
        parses(&post_code);
        assert!(post_code.contains("http_post("));
        assert!(!post_code.starts_with("let "));
    }
}
