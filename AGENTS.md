# AGENTS.md: Working on `paperlink`

Module map, invariants, and checks for developing `paperlink` and `paperlink-gui`.

## Workspace layout

- Root crate `paperlink` (`src/`): CLI binary and library crate (`edition = "2024"`, MSRV `1.85`, zero C dependencies).
- Desktop crate `paperlink-gui` (`paperlink-gui/src/`): Linux and Windows native GUI (`eframe`/`egui` + `rfd` with `xdg-portal` + `async-std`).
- Embedded templates: `templates/latex-article/` and `templates/typst-article/` (loaded via `include_str!` in `src/templates.rs`).
- Agent skills: `skills/paperlink/` and `skills/paperlink-sync/`.
- Integration tests: `tests/{common/mod,init_link,sync_metrics,status_verify,security}.rs`.

## Module map (`src/`)

| Module | Responsibility |
| :--- | :--- |
| `cli.rs` / `main.rs` | `clap` subcommands and exit-code mapping (`0`/`1`/`2`/`3`). |
| `error.rs` | `PaperlinkError` (`thiserror`), `From<walkdir::Error>`, and exhaustive `exit_code()`. |
| `config.rs` | `sync.toml` / `.paperlink.local.toml`, `MANIFEST_FILENAME`, root discovery, and path/symlink boundary checks. |
| `git.rs` | Read-only system `git` queries (`GIT_OPTIONAL_LOCKS=0`, Windows `CREATE_NO_WINDOW`) and remote URL credential stripping. |
| `hash.rs` | 64 KiB streaming SHA-256 hashing (`EINTR`-safe), single-pass copy-and-hash, and atomic temp-file writes. |
| `metrics.rs` / `render.rs` | JSON/TOML/CSV metric loading, formatting, single-pass LaTeX/Typst escaping, and shared configured metric rendering. |
| `glob_resolve.rs` | `globset` + `walkdir` expansion, safe watch roots, and case-insensitive destination collision checks. |
| `manifest.rs` | Deterministic sorted `MANIFEST.json` schema and I/O. |
| `templates.rs` | Embedded built-in templates and `<config_dir>/paperlink/templates` overrides. |
| `discover.rs` | Read-only codebase artifact discovery and `sync.toml` selection updater (preserves globs, CSV tables, and format rules). |
| `init.rs` / `interactive.rs` | `init`, `link`, `.code-workspace` writer, and zero-dep `wizard` / `select` CLI prompts. |
| `sync.rs` / `status.rs` / `verify.rs` / `watch.rs` | Incremental sync/prune, drift classification, standalone `.tex`/`.typ` verifier, and debounced `notify` watcher. |

## Coding rules

1. Keep `#![forbid(unsafe_code)]` across both crates.
2. Never call `.unwrap()` outside `#[cfg(test)]` or `tests/`.
3. Never call `std::env::set_var` or `std::env::remove_var` in unit tests (Rust 2024 `unsafe`). Pass environment overrides as function arguments or via `Command::env` in integration tests.
4. Keep MSRV `1.85` compatibility in `paperlink`: avoid Rust 1.88+ `let` chains (`if let ... && ...`) and post-1.85 stdlib APIs.
5. Keep Invariant 1 (zero writes inside `code_dir`) and Invariant 2 (`sync` writes only inside `<paper_dir>/<output.dir>/`).
6. Keep `paperlink-gui` responsive: never run `git` or filesystem scans on the `egui` UI thread; run I/O on worker threads and cache previews.

## Verification commands

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked
cargo build --workspace --release --locked
```

Regenerate README screenshots (Windows or Linux desktop):

```sh
cargo run -p paperlink-gui --example capture_screenshots
```
