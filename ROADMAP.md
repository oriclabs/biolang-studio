# BioLang Studio roadmap

The aim is the workflow of RStudio and the comfort of a modern editor, on a
native BioLang session. Order matters: basics, then everyday features, then
modes.

## Done

- Editor with BioLang colouring, console, REPL line, variables, table grid,
  plot view, file sidebar, menu bar, light/dark/system theme, format document.
- Stop a run (Shift+F5). Checked between statements and calls, so one
  long-running builtin finishes first.
- Unsaved-changes prompt on closing a tab, exit, and window close.
- Copy Console Output (Run menu).
- Run the selection or the statement under the cursor (Ctrl+Enter), then move
  to the next statement.
- Tabbed left pane: Files, Examples (the scripts in `examples/`, opened as
  unsaved copies), Help (searchable builtin reference). The Rosalind packs are
  not embedded: they are `publish_source = false`.
- Tabs in the centre: several files open at once (Ctrl+W closes one), and a
  paged table viewer for CSV, TSV, BED, GFF/GTF, VCF, FASTA, FASTQ, SAM, BAM,
  bigWig, and `.gz`/`.bgz` files (100,000 rows per page with Prev/Next
  navigation, "Load into Session", and "Open as Text"), plus a standalone
  `biolang-view <file>` binary sharing the same viewer and Column Stats drawer.
- Viewers for FASTA (id, length, GC%), FASTQ (length, mean quality), SAM, BAM,
  bigWig, `.gz`/`.bgz` compressed text formats, and images (SVG, PNG, JPEG, GIF,
  WebP, BMP).
- Console lines can be selected with the mouse and copied; runtime warnings
  render in the console; Up and Down in the REPL line walk through persistent
  history saved across restarts.
- Pipe X-Ray tab in the inspector: per-stage `|>` row flow (`in → out` and
  retention %), proportional timing bars, automatic highlighting of the first
  stage that emptied rows or failed, and click-to-jump to the stage line.
- Native `.bln` / `.bl.md` Notebook mode: Markdown prose cells (live preview +
  edit) interleaved with BioLang code cells (`# @skip`, `# @hide`, `# @echo`,
  `# @hide-output`), `Run Cell` / `Run All` (`F5`) / `Ctrl+Enter` cell stepping,
  inline stdout/warnings/tables/plots, cell add/move/delete, save back to `.bln`,
  and one-click `Export .bl`.
- Contextual Script Editor toolbar directly above the code (`▶ Run F5`,
  `▶ Step Ctrl+Enter`, `Format`, `Save`), keeping Run controls beside the code
  you are editing instead of the far window corner.
- Left-sidebar **Git** tab (`Files | Examples | Help | Git`): branch name,
  staged/unstaged/untracked status, stage/unstage/stage-all, colored inline
  unified diff preview, jump-to-file, and commit.
- **Bio API Client** (`View > Bio API Client` or Command Palette): interactive
  query builder for BioLang's bioinformatics databases (Ensembl, NCBI, UniProt,
  ClinVar, gnomAD, GTEx, KEGG, Reactome, GO, STRING, Open Targets, cBioPortal,
  PDB, GEO, UCSC, BioContainers, nf-core) plus a Raw HTTP (`GET`/`POST`) tab
  with live BioLang code generation, one-click `Run in Session`, `Open as
  Script`, `Copy Code`, and API cache status / `Clear Cache`.
- **Command Palette & Quick Open** (`Ctrl+Shift+P` / `Commands…`): search and
  run any action, switch open tabs, or open workspace files from the keyboard.
- **Restart Session** (`Run > Restart Session`) for a clean reproducible slate,
  filtered/sorted **`Export…`** (CSV/TSV) on every viewed or result table,
  one-click **`Plot`** histograms, top-value bar charts, 2D **`Scatter`**
  plots (with Pearson `r`), and **`Volcano`** (`-log10(Y)` with `p=0.05`
  threshold & auto-detected `log2FC`/`padj` axes) directly from the Column
  Stats drawer, **New Bio Project…** starter templates (RNA-seq DE, Variant QC,
  Sequence QC, Minimal Pipeline), and a **Run History** inspector tab
  (`Variables | Pipe X-Ray | History`) with status, timings, one-click `Re-run`,
  `Copy`, and reproducible `Export .bl` session log export.
- Workspace **Find in Files** (`Ctrl+Shift+F` / `Search` sidebar tab): case
  toggle, bounded recursive scan across editable files, and click-to-jump to
  exact line & column.
- Workspace **Layout Modes** (`Workbench` / `Analysis` / `Focus` via `View`
  menu or top-bar toggle) plus richer `DNA`/`RNA`/`Protein` variable summaries
  and one-click `describe` / `summary` actions in the Variables inspector.
- Interactive **Terminal** tab beside Console (`Console | Terminal`): runs
  workspace shell commands (`bl`, `samtools`, `bcftools`, `git`, etc.) with
  streaming stdout/stderr, persistent `cd` directory tracking, `Up`/`Down`
  command history, ANSI stripping, and instant process Kill.
- Native multi-track Genome Browser (`View > Genome Browser` or `Genome Track`
  from any BED, GFF, VCF, SAM, BAM, or bigWig tab): pan/zoom across genomic
  regions, uses `bl-bio` indexed readers (`.bai`/`.csi`, `.tbi`, bigWig R-tree)
  with unindexed fallback, packed interval & read pileup lanes, alignment
  coverage depth histograms, variant tracks, signal tracks, and
  click-to-inspect feature details with one-click `Zoom to Feature`.
- Cross-platform GitHub Actions CI (`ci.yml`) and tagged Release workflow
  (`release.yml`) packaging `biolang-studio` + `biolang-view` for Windows,
  macOS, and Linux.
- Workspace memory: reopens the last folder, open file tabs, active tab, and
  Pipe X-Ray preference when launched without CLI file arguments.
- Cross-platform GitHub Actions CI (`windows`, `macos`, `ubuntu`) testing
  `biolang_studio`, `biolang-studio`, and `biolang-view`.
- `--run` on the command line opens a script and runs it.
- Tables sort by clicking a column header (numbers as numbers, missing
  values last), support structured biologist filters (`chrom=chr17 padj<0.05`,
  `score!=NA`, `gene~BRCA`, genomic regions like `chr17:7661779-7687538`),
  open in a full-width centre tab, and include a live **Column Stats** drawer
  (missing %, unique count, min/median/max, mean ± SD, IQR, 12-bin sparkline
  histograms, and clickable top category bars). Clicking a variable in the
  inspector evaluates it, which shows a table in the results panel.
- Plots: tables and plots stay in the results panel across runs (the last
  40; View > Clear Tables and Plots empties it), a plot opens large in a
  centre tab, copies directly to the clipboard as PNG or SVG, and saves as SVG
  or PNG with selectable 1× / 2× / 4× export scales.
- **Editor intelligence** in both `.bl` scripts and `.bln` notebook code cells:
  autocomplete while typing and on `Ctrl+Space` (including `.` completions for
  live `Table` columns, `Record` fields, and `|row| row.` pipe lambdas), inline
  **Hover Documentation** (mouse hover or `Ctrl+K` showing builtin signatures,
  live session variables with column lists, and local `#` doc-comments),
  **Go-to-Definition** (`F12` or `Ctrl+Click` / `Cmd+Click`, both same-file and
  cross-file across imported/workspace `.bl` files), **`@` Symbol Picker**
  (`Edit > Go to Symbol…` or `@` in the Command Palette for functions, pipelines,
  and notebook headings), live syntax errors via `bl-language`, and AST
  **Semantic Warnings** (pipe-aware builtin arity mismatches, duplicate
  top-level definitions, and unused function locals).
- **Project-scoped workspace memory**: each opened project folder remembers its
  own open tabs, active tab, layout mode (`Workbench` / `Analysis` / `Focus`),
  Pipe X-Ray preference, and project-scoped REPL command history across
  restarts and folder switches.

## Next: everyday features

1. Downloadable packs: an index hosted on lang.bio, a local cache folder, and
   an Available / Installed list in the Examples tab, with the same fetch in
   the CLI. The small built-in examples stay so the tab works offline. This is
   for content that cannot or should not be embedded (the Rosalind packs are
   `publish_source = false`; whether they may be hosted at all is a licensing
   question to settle first), not for exe size: the embedded examples are
   about 1 MB of 54.

## Later

- Remote runs (SSH/cluster): still in the Tauri workbench today.
- 3D structure viewing. The Tauri workbench uses NGL, a web library, and there
  is no native equivalent ready to use, so structures stay there for now.
- Linked selection between the grid and plots.
- Interrupting inside long builtins and `par_map` workers.

## Last: workspace modes

Bioinformatician, Statistical, Pipeline, Teaching: named arrangements of the
panels over one shared session. Worth adding once modes have panels that
differ, not before.
