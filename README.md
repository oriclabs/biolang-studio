# BioLang Studio (GPUI, retired)

> **Retired.** This GPUI app is no longer developed. BioLang Studio continues as
> the Tauri app in `biolang-apps`. See [RETIRED.md](RETIRED.md).

A native desktop workbench for [BioLang](https://github.com/oriclabs/biolang),
built on [GPUI](https://gpui-kit.com).

The interpreter is embedded in-process. A session keeps its variables between
runs, so the inspector shows them and the REPL continues from a script's state.

## Run

```
cargo run --bin biolang-studio -- path/to/project      # or files to open, or nothing
cargo run --bin biolang-studio -- --run script.bl      # open a script and run it
cargo run --bin biolang-view -- calls.vcf.gz reads.bam # standalone bio file viewer
```

`rust-toolchain.toml` pins Rust 1.100.1, which GPUI needs.

### Local development against a sibling `biolang` checkout

`Cargo.toml` pulls `bl-*` crates from `https://github.com/oriclabs/biolang`.
To build against an unpushed local `../biolang` checkout instead, copy
`.cargo/config.toml.example` to `.cargo/config.toml` (gitignored). To refresh
embedded examples and builtin metadata from `../biolang`, run
`./scripts/sync-assets.ps1`.

## Keys

On macOS, use `Cmd` in place of `Ctrl` (except `Ctrl+Space` for completions).

| Key | Action |
| --- | --- |
| F5 | Run the script |
| Ctrl+Enter | Run the selection, or the statement under the cursor, and move to the next |
| Shift+F5 | Stop the run |
| Enter in the REPL line | Evaluate in the same session |
| Shift+Alt+F | Format document |
| Ctrl+Shift+P | Command Palette & Quick File Open |
| Ctrl+Shift+F | Find in workspace files |
| Ctrl+S / Ctrl+O / Ctrl+Shift+O / Ctrl+N | Save / open file / open folder / new file |
| Ctrl+W | Close the tab |
| Ctrl+Space | Show completions (including `.` table columns and record fields) |
| F12 / Ctrl+Click | Go to definition (`fn`, `let`, `const`, `pipeline`, `struct`, `enum`) |
| Ctrl+K / Mouse hover | Show inline hover documentation for builtins, live variables, and local definitions |
| Up / Down in the REPL line | Earlier / later commands (saved between launches) |
| Ctrl+L | Clear console |

Light, dark, or system theme is under View and is remembered. The last opened
workspace folder, open tabs, and Pipe X-Ray toggle are also restored on launch
when no CLI paths are given.

## Layout

- `src/session.rs`: the interpreter thread and the view data it sends the UI.
- `src/app.rs`: the window.
- `src/highlight.rs`: syntax colouring.
- `src/select.rs`: what Ctrl+Enter runs.
- `src/viewer.rs`, `src/table.rs`, `src/table_stats.rs`: reading tabular, sequence, alignment, and signal files (CSV/TSV, BED, GFF/GTF, VCF, FASTA, FASTQ, SAM, BAM, bigWig, plus `.gz`/`.bgz`), structured/genomic table filtering, live column statistics with sparkline histograms, and one-click Quick-Plot SVG histograms, top-value bar charts, 2D scatter plots (with Pearson r), and `-log10(Y)` Volcano plots.
- `src/templates.rs`: starter BioLang project scaffolder (`File > New Bio Project…`) for RNA-seq DE, Variant Filtering, Sequence QC, and Minimal Pipeline projects.
- `src/bin/biolang_view.rs`: standalone lightweight `biolang-view` file inspector binary.
- `src/palette.rs`: Command Palette (`Ctrl+Shift+P`), Quick File Open, and `@` Document Symbol / Notebook Heading jump (`Edit > Go to Symbol…`).
- `src/editor_lsp.rs`, `src/complete.rs`: native editor intelligence — hover docs (builtins, live session variables/columns, local definitions), same-file & cross-file Go-to-Definition (`F12` / `Ctrl+Click`), `.` completions for live tables & pipe lambdas, and AST semantic warnings (pipe-aware builtin arity checks, duplicate definitions, unused function locals).
- `src/settings.rs`, `src/history.rs`: theme, sidebar, and per-project workspace memory (open tabs, active tab, layout mode, Pipe X-Ray, and project-scoped REPL history).
- `src/api_client.rs`: interactive Bio API Client & Raw HTTP builder (`View > Bio API Client`) covering Ensembl, NCBI, UniProt, ClinVar, gnomAD, GTEx, KEGG, Reactome, GO, STRING, Open Targets, cBioPortal, PDB, GEO, UCSC, BioContainers, nf-core, and raw `http_get`/`http_post`.
- `src/run_history.rs`: session Run History & Provenance log (duration, status, replay, copy, and reproducible `session_log.bl` export).
- `src/search.rs`: fast recursive Find-in-Files workspace search.
- `src/terminal.rs`: interactive workspace shell terminal tab (streaming stdout/stderr, `cd` tracking, process kill, command history).
- `src/git_panel.rs`: Git sidebar tab (branch, status, stage/unstage, inline unified diff preview, commit).
- `src/genome.rs`: native multi-track Genome Region Track Viewer (BED, GFF, VCF, SAM, BAM, bigWig via `bl-bio` indexed readers + unindexed fallback).
- `src/notebook.rs`: BioLang literate notebook (`.bln` / `.bl.md`) parser, serializer, and `.bl` script exporter.
- `src/pipe_xray.rs`: per-stage `|>` row counts, retention, timings, and click-to-jump tracing.
- `src/plot_export.rs`: PNG export (1× / 2× / 4× presets) and clipboard copy for plots.
- `src/complete.rs`: what autocomplete offers.
- `src/history.rs`: REPL command history.
- `src/library.rs`: embedded examples and the builtin reference.
- `src/files.rs`, `src/settings.rs`: file listing, saved theme and sidebar tab.

## Not here yet

See `ROADMAP.md`. In short: remote runs and 3D structure viewing. Stopping a
run works between statements and calls, so one long-running builtin finishes
first.
