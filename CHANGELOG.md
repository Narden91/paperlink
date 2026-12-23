# Changelog

All notable changes to `paperlink` are documented in this file.

## [0.1.0] - 2026-12-23

### Added
- `init` and `link` commands with built-in `latex-article` and `typst-article` templates, user template overrides, `.paperlink.local.toml`, and VS Code `.code-workspace` generation.
- `sync` command with streaming SHA-256 hashing, hash-checked incremental copies, atomic file replacement, stale file pruning, `--dry-run`, `--strict`, `--no-prune`, and `--json`.
- Metric loaders for JSON, TOML, key-value CSV, and wide `[[metrics.csv_tables]]` with deterministic LaTeX (`results.tex`) and Typst (`results.typ`) rendering, number formatting, and single-pass escaping.
- `status` command classifying Git and artifact drift with `--check` (exit code 3) and `--json`.
- Standalone `verify` command checking `MANIFEST.json` SHA-256 digests, comment-aware `.tex` and `.typ` macro and asset references, and `--strict` unused checks.
- Debounced `watch` command using `notify` with clean `Ctrl-C` shutdown (exit code 0).
- `template list`, `template path`, and `template show` subcommands.
- Interactive CLI wizard (`paperlink wizard` and `paperlink init -i`) with zero additional CLI dependencies.
- Native Linux and Windows desktop application (`paperlink-gui`) with OS folder pickers, live path preview, template selector, Light/Dark themes, and one-click `Sync`, `Status`, `Verify`, and `Link`.
- Releasable LLM agent skills (`skills/paperlink/`, `skills/paperlink-sync/`), codebase `AGENTS.md`, and `docs/screenshots/` GUI captures bundled with releases.
