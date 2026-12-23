---
name: paperlink
description: Operate the `paperlink` CLI to link a read-only scientific research codebase to a separate LaTeX or Typst manuscript repository, configure `sync.toml`, inspect drift with `status --json`, and verify manuscript integrity standalone with `verify --json`. Use when creating a linked manuscript, editing `sync.toml` or `.paperlink.local.toml`, connecting figures/tables/metrics to LaTeX or Typst, diagnosing exit code 3 drift or verification failures, or working across a `code_dir` and `paper_dir` pair.
---

# paperlink

Link a read-only research codebase (`code_dir`) to a separate LaTeX or Typst manuscript repository (`paper_dir`).

## Non-Negotiable Rules

1. Never write, create, or commit files inside `code_dir` for manuscript linking.
2. Never edit files inside `<paper_dir>/<output.dir>/` (default `generated/`) by hand. Edit `sync.toml` or the source code in `code_dir`, then run `paperlink sync`.
3. Never hardcode numeric results in `.tex` or `.typ` prose when a metric file exists. Export metrics through `[metrics]` and reference `\res{key}` (LaTeX) or `#res("key")` / `#results.key` (Typst).
4. Always pass `--json` when reading `sync`, `status`, or `verify` results programmatically.

## Core Commands

| Task | Command |
| :--- | :--- |
| Create sibling manuscript repo | `paperlink init <CODE_DIR> --paper <PAPER_DIR> --template latex-article` (or `typst-article`) |
| Interactive setup | `paperlink wizard` or `paperlink init --interactive` |
| Point existing manuscript to local code | `paperlink link <CODE_DIR> --paper <PAPER_DIR>` |
| Preview sync without disk writes | `paperlink sync --dry-run --json` |
| Sync (require clean Git repo) | `paperlink sync --strict --json` |
| Check Git + artifact drift | `paperlink status --check --json` |
| Verify standalone (no `code_dir` needed) | `paperlink verify --strict --json` |
| Live sync during experiments | `paperlink watch --debounce-ms 300` |
| Inspect available templates | `paperlink template list` / `paperlink template show <NAME>` |

`code_dir` resolution order: `--code <DIR>` > `PAPERLINK_CODE_DIR` > `.paperlink.local.toml`.

## Exit Codes

- `0`: Success; no drift or check failures.
- `1`: Operational error (I/O, invalid config/metrics, missing source, destination collision, path traversal).
- `2`: Invalid CLI arguments (`clap`).
- `3`: Policy or check failure (`sync --strict` on dirty/unborn/non-Git `code_dir`, `status --check` drift, `verify` missing keys/files or tampered manifest).

## Troubleshooting Exit Code 3

1. Run `paperlink status --json` or `paperlink verify --json` to read structured diagnostics.
2. `SOURCE_MODIFIED` or `NEW_IN_CONFIG`: run `paperlink sync` (commit `code_dir` first if using `--strict`).
3. `GENERATED_MODIFIED` or `TAMPER`: someone edited a file inside `generated/`. Revert manual edits by running `paperlink sync`.
4. `missing_macro_keys`: check the flattened key name in `generated/results.tex` or `generated/results.typ` and fix the `\res{...}` or `#res("...")` call.
5. `unused_keys` / `unused_artifacts` under `verify --strict`: reference the item in prose or remove the stale rule from `sync.toml` and re-sync.

## Detailed Schema

Read [references/sync-toml-schema.md](references/sync-toml-schema.md) when editing `sync.toml`, configuring glob rules, adding `[[metrics.csv_tables]]`, or setting `[metrics.format.<key>]` options.
