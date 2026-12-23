# Changelog

Changes to `paperlink` and `paperlink-gui`.

## [0.1.0] - 2026-12-23

### Added
- `init` and `link` commands with built-in `latex-article` and `typst-article` templates, user template overrides, `.paperlink.local.toml`, and VS Code `.code-workspace` generation.
- `select` command and read-only codebase discovery (`src/discover.rs`) to toggle figures, tables, files, and metrics in `sync.toml` while keeping existing glob rules, `[[metrics.csv_tables]]`, and `[metrics.format.*]` entries.
- `sync` command with single-pass streaming SHA-256 hashing during atomic copies, hash-checked incremental writes, stale file pruning, `--dry-run`, `--strict`, `--no-prune`, and `--json`.
- Metric loaders for JSON, TOML, two-column CSV, and wide `[[metrics.csv_tables]]` with deterministic LaTeX (`results.tex`) and Typst (`results.typ`) formatting (including combined `scientific` + `percent`) and single-pass escaping.
- `status` command classifying Git and artifact drift with `--check` (exit code `3`) and `--json`.
- Standalone `verify` command checking `MANIFEST.json` SHA-256 hashes, comment- and string-aware `.tex` (`\res`, `\includegraphics`, `\input`, `\include`) and `.typ` (`#res`, `results.*`, `#image`, `#import`, `#include`, `/generated/`, and relative `../generated/`) references, and `--strict` unused checks.
- Debounced `watch` command using `notify` with watcher setup before initial sync, stale-root unwatching, and clean `Ctrl-C` shutdown (exit code `0`).
- `template list`, `template path`, and `template show` subcommands.
- Interactive CLI wizard (`paperlink wizard` and `paperlink init -i`) with zero extra dependencies.
- Linux and Windows desktop app (`paperlink-gui`) with native folder pickers, background Git status checks, live path previews, visual `Select Artifacts (sync.toml)` checklist, light/dark themes, and `Sync`, `Status`, `Verify`, and `Link` actions.
- Agent skill packages (`skills/paperlink/`, `skills/paperlink-sync/`), `AGENTS.md`, CI checks (`fmt`, `clippy`, `rustdoc -D warnings`, cross-OS tests, MSRV `1.85`), and release archives with GUI screenshots.
