# Contributing to paperlink

See [`AGENTS.md`](AGENTS.md) for the module map and invariants.

## Requirements

- Rust 1.85 or newer (`edition = "2024"`).
- `git` on `PATH` for integration tests.
- Optional: `latexmk` and `pdflatex` to run the local LaTeX compile test.

## Coding rules

- Keep `#![forbid(unsafe_code)]` across `paperlink` and `paperlink-gui`.
- Do not call `.unwrap()` outside `#[cfg(test)]` or `tests/`; return `Result<T, PaperlinkError>`.
- Do not call `std::env::set_var` or `std::env::remove_var` in unit tests. Pass environment overrides as function arguments in library code and via `Command::env` in integration tests.
- Keep MSRV `1.85` compatibility in `paperlink` (avoid Rust 1.88+ `let` chains and post-1.85 stdlib APIs).
- Keep all generated files deterministic (`/` path separators, `\n` line endings, lexicographical order).
- Never write inside `code_dir`.

## Local checks

Run these checks before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked
cargo build --workspace --release --locked
```

On Windows PowerShell:

```powershell
$env:RUSTDOCFLAGS="-D warnings"; cargo doc --workspace --no-deps --locked; Remove-Item Env:RUSTDOCFLAGS
```

To regenerate the desktop screenshots in `docs/screenshots/`:

```sh
cargo run -p paperlink-gui --example capture_screenshots
```
