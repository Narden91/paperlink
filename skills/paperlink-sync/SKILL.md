---
name: paperlink-sync
description: Sync new experiment figures, tables, and scalar metrics from a research codebase into a `paperlink`-managed LaTeX or Typst manuscript without hardcoded numbers or drift. Use when updating paper results after running experiments, adding new plots or tables to a manuscript, preparing a submission build, or checking that manuscript numbers match code outputs.
---

# paperlink-sync

Update a manuscript from experiment outputs without modifying `code_dir` or hand-copying numbers.

## Steps

1. Inspect the current state inside `<paper_dir>`:
   ```sh
   paperlink status --json
   ```
   Confirm `code_dir` resolves and check for `SOURCE_MODIFIED`, `NEW_IN_CONFIG`, or `MISSING_SOURCE` items.

2. Inspect new outputs in `code_dir` (read-only):
   - Locate new figures (`.pdf`, `.png`, `.svg`), tables (`.tex`, `.typ`), or metric files (`.json`, `.toml`, `.csv`).
   - Do not create or edit files inside `code_dir`.

3. Update `<paper_dir>/sync.toml` (directly, or interactively with `paperlink select`):
   - Add new figure, table, file, or metric source entries.
   - Configure `[metrics.format.<key>]` (`decimals`, `percent`, `thousands`, `scientific`) instead of rounding manually in prose.
   - Remove obsolete entries so pruning deletes stale files inside `generated/`.

4. Preview, then run sync:
   ```sh
   paperlink sync --dry-run --json
   paperlink sync --json
   ```
   For submission builds, pass `--strict` so dirty or uncommitted `code_dir` states fail with exit code `3`.

5. Reference the synced outputs in manuscript prose:
   - Read exported keys from `generated/results.tex` (`\defres{<key>}{...}`) or `generated/results.typ`.
   - Replace hardcoded numbers in `.tex` with `\res{<key>}` and in `.typ` with `#res("<key>")` or `#results.<key>`.
   - Point figure and table inclusions to `generated/figures/...` and `generated/tables/...` (or `/generated/...` / `../generated/...` from Typst subdirectories).

6. Run standalone verification:
   ```sh
   paperlink verify --strict --json
   ```
   Fix every missing key, broken asset path, tampered file, or unused generated artifact until exit code is `0`.

7. Compile the manuscript when `latexmk` or `typst` is installed:
   - LaTeX: `latexmk -pdf -interaction=nonstopmode main.tex`
   - Typst: `typst compile main.typ`

## Guardrails

- Never copy figures or edit `generated/results.tex` by hand; run `paperlink sync`.
- If `sync --strict` exits `3`, ask the user to commit or stash changes in `code_dir` instead of running `git commit` on your own.
- Report the exact commit SHA from `generated/MANIFEST.json` when summarizing updated results.
