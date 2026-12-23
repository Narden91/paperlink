---
name: paperlink-sync
description: Sync new experiment figures, tables, and scalar metrics from a research codebase into a `paperlink`-managed LaTeX or Typst manuscript and verify zero hardcoded numbers or drift. Use when updating paper results after running experiments, adding new plots or tables to a manuscript, preparing a submission build, or checking that manuscript numbers match code outputs.
---

# paperlink-sync

Update a manuscript from experiment outputs without polluting `code_dir` or introducing unverified numbers.

## Steps

1. **Inspect current state** inside `<paper_dir>`:
   ```sh
   paperlink status --json
   ```
   Confirm `code_dir` resolves and identify `SOURCE_MODIFIED`, `NEW_IN_CONFIG`, or `MISSING_SOURCE` items.

2. **Check new outputs in `code_dir`** (read-only):
   - Locate new figures (`.pdf`, `.png`), tables (`.tex`, `.csv`), or metric files (`.json`, `.toml`, `.csv`).
   - Do not create or edit files inside `code_dir` for manuscript sync.

3. **Update `<paper_dir>/sync.toml`**:
   - Add new figure, table, file, or metric source entries.
   - Add `[metrics.format.<key>]` rules (`decimals`, `percent`, `thousands`, `scientific`) instead of rounding manually in prose.
   - Remove obsolete entries so pruning cleans stale files from `generated/`.

4. **Preview then apply sync**:
   ```sh
   paperlink sync --dry-run --json
   paperlink sync --json
   ```
   For submission or camera-ready runs, pass `--strict` so dirty or uncommitted `code_dir` states fail with exit code `3`.

5. **Insert references in manuscript prose**:
   - Inspect exported keys in `generated/results.tex` (`\defres{<key>}{...}`) or `generated/results.typ`.
   - Replace hardcoded numbers in `.tex` with `\res{<key>}` and in `.typ` with `#res("<key>")` or `#results.<key>`.
   - Reference copied assets via `generated/figures/...` and `generated/tables/...`.

6. **Verify standalone integrity**:
   ```sh
   paperlink verify --strict --json
   ```
   Fix every missing key, broken asset path, tampered file, or unused generated artifact until exit code is `0`.

7. **Compile manuscript** (when `latexmk` or `typst` is installed):
   - LaTeX: `latexmk -pdf -interaction=nonstopmode main.tex`
   - Typst: `typst compile main.typ`

## Guardrails

- Never copy figures or edit `generated/results.tex` manually; always go through `paperlink sync`.
- If `sync --strict` exits `3`, ask the user to commit or stash changes in `code_dir` instead of running `git commit` without permission.
- Report exact commit SHA from `generated/MANIFEST.json` when summarizing updated results.
