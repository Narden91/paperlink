# AGENTS.md — Working on the `paperlink` Codebase

This file gives coding agents the exact map, invariants, and checks for developing `paperlink` and `paperlink-gui`.

## Workspace Layout

- Root crate `paperlink` (`src/`): CLI binary + library crate (`edition = "2024"`, MSRV `1.85`, zero C dependencies).
- Desktop crate `paperlink-gui` (`paperlink-gui/src/`): Linux + Windows native GUI (`eframe`/`egui` + `rfd` with `xdg-portal` + `async-std`).
- Embedded templates: `templates/latex-article/` and `templates/typst-article/` (included via `include_str!` in `src/templates.rs`).
- Releasable LLM agent skills: `skills/paperlink/` and `skills/paperlink-sync/`.
- Integration tests: `tests/{common/mod,init_link,sync_metrics,status_verify,security}.rs`.

## Module Map (`src/`)

| Module | Responsibility |
| :--- | :--- |
| `cli.rs` / `main.rs` | `clap` command definitions and exit-code mapping (`0`/`1`/`2`/`3`). |
| `error.rs` | `PaperlinkError` (`thiserror`) and exhaustive `exit_code()`. |
| `config.rs` | `sync.toml` / `.paperlink.local.toml`, root discovery, path traversal & symlink boundary checks. |
| `git.rs` | Read-only system `git` queries (`GIT_OPTIONAL_LOCKS=0`, Windows `CREATE_NO_WINDOW`) and URL credential stripping. |
| `hash.rs` | 64 KiB streaming SHA-256 hashing and atomic temp-file writes. |
| `metrics.rs` / `render.rs` | JSON/TOML/CSV metric flattening, formatting, single-pass LaTeX/Typst escaping. |
| `glob_resolve.rs` | `globset` + `walkdir` expansion and destination collision detection. |
| `manifest.rs` | Deterministic sorted `MANIFEST.json` schema and I/O. |
| `templates.rs` | Embedded built-in templates and `<config_dir>/paperlink/templates` overrides. |
| `init.rs` / `interactive.rs` / `discover.rs` | `init`, `link`, `.code-workspace` writer, read-only artifact discovery, and zero-dep `wizard`/`select` CLI prompts. |
| `sync.rs` / `status.rs` / `verify.rs` / `watch.rs` | Incremental sync/prune, drift classification, standalone `.tex`/`.typ` verifier, debounced `notify` loop. |

## Non-Negotiable Coding Rules

1. Keep `#![forbid(unsafe_code)]` across both crates.
2. Never call `.unwrap()` outside `#[cfg(test)]` or `tests/`.
3. Never call `std::env::set_var` or `std::env::remove_var` in unit tests (Rust 2024 `unsafe`). Pass env overrides as function parameters or via `Command::env` in integration tests.
4. Keep MSRV `1.85` compatibility in `paperlink`: do not use Rust 1.88+ `let` chains (`if let ... && ...`) or post-1.85 stdlib APIs.
5. Preserve Invariant 1 (zero writes inside `code_dir`) and Invariant 2 (`sync` writes only inside `<paper_dir>/<output.dir>/`).
6. Keep `paperlink-gui` responsive: never run `git` or filesystem scans on every `egui` frame; cache previews and run I/O on worker threads.

## Verification Commands

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
```

Regenerate README screenshots (Windows/Linux desktop):

```sh
cargo run -p paperlink-gui --example capture_screenshots
```
