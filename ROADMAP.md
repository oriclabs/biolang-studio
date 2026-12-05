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
  table viewer for CSV, TSV, BED, GFF/GTF and VCF with "Load into Session"
  and "Open as Text". The viewer reads the first 100,000 rows.
- Viewers for FASTA (id, length, GC%), FASTQ (length, mean quality), SAM, BAM,
  bigWig, `.gz`/`.bgz` compressed text formats, and images (SVG, PNG, JPEG, GIF,
  WebP, BMP).
- Console lines can be selected with the mouse and copied; runtime warnings
  render in the console; Up and Down in the REPL line walk through persistent
  history saved across restarts.
- Pipe X-Ray tab in the inspector: per-stage `|>` row flow (`in → out` and
  retention %), proportional timing bars, automatic highlighting of the first
  stage that emptied rows or failed, and click-to-jump to the stage line.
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
  centre tab, and saves as SVG or PNG.
- Autocomplete while typing and on Ctrl+Space: session variables first, then
  names in the file, then builtins (with signatures) and keywords. Syntax
  errors are underlined as you type. Both use `bl-language`, the services the
  LSP and the browser editors share.

## Next: everyday features

1. Viewers, remaining: paged reading so a table is not limited to its first
   100,000 rows, and a standalone `biolang-view <file>` binary over `src/viewer.rs`.
2. Plots: copy to the clipboard, and a chosen size for PNG export (it is
   twice the plot's own size today).
4. Editor intelligence, remaining: completions after a dot (fields and
   columns), hover documentation, go to definition, and warnings beyond syntax
   errors. These need `bl-lsp`'s analysis, which is a binary today and would
   have to expose a library.
5. Projects: a folder remembers its open files, layout, and history.
6. Downloadable packs: an index hosted on lang.bio, a local cache folder, and
   an Available / Installed list in the Examples tab, with the same fetch in
   the CLI. The small built-in examples stay so the tab works offline. This is
   for content that cannot or should not be embedded (the Rosalind packs are
   `publish_source = false`; whether they may be hosted at all is a licensing
   question to settle first), not for exe size: the embedded examples are
   about 1 MB of 54.

## Later

- Notebooks (`.bln`), terminal, Git, remote runs: all in the Tauri workbench
  today.
- 3D structure viewing. The Tauri workbench uses NGL, a web library, and there
  is no native equivalent ready to use, so structures stay there for now.
- A genome browser with tracks, and a pileup view for alignments.
- Inline row counts and timings per `|>` stage; linked selection between the
  grid and plots. These need runtime work, not only UI.
- Interrupting inside long builtins and `par_map` workers.

## Last: workspace modes

Bioinformatician, Statistical, Pipeline, Teaching: named arrangements of the
panels over one shared session. Worth adding once modes have panels that
differ, not before.
