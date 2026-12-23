---
name: paperlink
description: Operate the `paperlink` CLI to link a read-only scientific research codebase to a separate LaTeX or Typst manuscript repository, select or edit `sync.toml` rules, inspect drift with `status --json`, and verify manuscript integrity standalone with `verify --json`. Use when creating a linked manuscript, editing `sync.toml` or `.paperlink.local.toml`, connecting figures/tables/metrics to LaTeX or Typst, diagnosing exit code 3 drift or verification failures, or working across a `code_dir` and `paper_dir` pair.
---

# paperlink

Link a read-only research codebase (`code_dir`) to a separate LaTeX or Typst manuscript repository (`paper_dir`).

## Rules

1. Never create, edit, or commit files inside `code_dir` for manuscript linking.
2. Never edit files inside `<paper_dir>/<output.dir>/` (default `generated/`) by hand. Update `sync.toml` (directly or with `paperlink select`) or the source code in `code_dir`, then run `paperlink sync`.
3. Do not hardcode numeric results in `.tex` or `.typ` prose when a metric file exists. Export metrics through `[metrics]` and reference `\res{key}` (LaTeX) or `#res("key")` / `#results.key` (Typst).
4. Pass `--json` when reading `sync`, `status`, or `verify` output from a script or agent.

## Core commands

| Task | Command |
| :--- | :--- |
| Create sibling manuscript repo | `paperlink init <CODE_DIR> --paper <PAPER_DIR> --template latex-article` (or `typst-article`) |
| Interactive setup | `paperlink wizard` or `paperlink init --interactive` |
| Point existing manuscript to local code | `paperlink link <CODE_DIR> --paper <PAPER_DIR>` |
| Pick figures, tables, files, and metrics interactively | `paperlink select --paper <PAPER_DIR>` (`--all-files` includes all extensions) |
| Preview sync without disk writes | `paperlink sync --dry-run --json` |
| Sync (require clean Git repo) | `paperlink sync --strict --json` |
| Check Git and artifact drift | `paperlink status --check --json` |
| Verify standalone (no `code_dir` needed) | `paperlink verify --strict --json` |
| Live sync during experiments | `paperlink watch --debounce-ms 300` |
| Inspect templates | `paperlink template list` / `paperlink template show <NAME>` |

`code_dir` resolution order: `--code <DIR>`, then `PAPERLINK_CODE_DIR`, then `.paperlink.local.toml`.

## Exit codes

- `0`: Command succeeded with no drift or verification failures.
- `1`: Operational error (I/O, invalid config or metrics, missing source, destination collision, path traversal).
- `2`: Invalid CLI arguments (`clap`).
- `3`: Policy or check failure (`sync --strict` on dirty, unborn, or non-Git `code_dir`; `status --check` drift; `verify` missing keys, broken asset paths, tampered files, or strict unused items).

## Troubleshooting exit code 3

1. Run `paperlink status --json` or `paperlink verify --json` to read structured diagnostics.
2. `SOURCE_MODIFIED` or `NEW_IN_CONFIG`: run `paperlink sync` (commit `code_dir` first if using `--strict`).
3. `GENERATED_MODIFIED` or `TAMPER`: someone edited a file inside `generated/`. Restore it by running `paperlink sync`.
4. `missing_macro_keys`: check the flattened key in `generated/results.tex` or `generated/results.typ` and fix the `\res{...}` or `#res("...")` call.
5. `unused_keys` or `unused_artifacts` under `verify --strict`: reference the item in prose, or remove the stale entry from `sync.toml` and re-sync.

## Detailed schema

Read [references/sync-toml-schema.md](references/sync-toml-schema.md) when editing `sync.toml`, configuring glob rules, adding `[[metrics.csv_tables]]`, or setting `[metrics.format.<key>]` options.
