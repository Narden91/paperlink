# paperlink

`paperlink` connects a scientific research codebase to a separate LaTeX or Typst manuscript repository without modifying the codebase. It copies declared figures, tables, and data files into `<paper_dir>/generated/`, generates deterministic LaTeX (`\res{key}`) and Typst (`#res("key")`) macros from JSON, TOML, or CSV metrics, and records source Git commits and SHA-256 hashes in `generated/MANIFEST.json`.

Both the CLI (`paperlink`) and the Linux/Windows desktop app (`paperlink-gui`) include an assisted selector (`paperlink select` / **Select Artifacts**) so you can scan a codebase and check or uncheck files instead of typing every path into `sync.toml` by hand.

## How it works

```mermaid
flowchart LR
    Code["study-code\n(Git repo 1, read-only)"] -->|"paperlink sync\n(zero writes)"| Sync["paperlink CLI / GUI"]
    Cfg["study-paper/sync.toml\n+ .paperlink.local.toml"] --> Sync
    Sync -->|"figures, tables, files"| Gen["study-paper/generated/"]
    Sync -->|"JSON / TOML / CSV metrics"| Res["results.tex & results.typ"]
    Sync -->|"commit SHA + SHA-256"| Man["generated/MANIFEST.json"]
    Gen --> Build["latexmk / typst compile"]
    Res --> Build
```

## Desktop app (Linux and Windows)

`paperlink-gui` uses native folder dialogs (Win32 on Windows, `xdg-desktop-portal` on Linux), runs codebase scans and Git checks on background threads, and switches between light and dark themes.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshots/gui-create-light.png" alt="Create Manuscript tab in light mode" />
      <p align="center"><sub><b>Create Manuscript (light):</b> choose the codebase, destination folder, and LaTeX or Typst template with a live path preview.</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/gui-select-dark.png" alt="Select Artifacts panel in dark mode" />
      <p align="center"><sub><b>Select Artifacts (dark):</b> scan the codebase read-only, check or uncheck files, pick categories or destinations, then save and sync.</sub></p>
    </td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/gui-manage-dark.png" alt="Manage Manuscript tab with sync output log in dark mode" width="660" />
  <br />
  <sub><b>Manage Manuscript (dark):</b> run <code>Sync</code>, <code>Status</code>, <code>Verify</code>, or <code>Link Codebase</code> with color-coded logs.</sub>
</p>

## Installation

Building from source requires Rust 1.85 or newer (`edition = "2024"`). Prebuilt archives for tagged `v*.*.*` releases also include `paperlink`, `paperlink-gui` (Linux and Windows), and the `skills/` directory.

```sh
# CLI binary (zero C dependencies)
cargo install --path .

# Linux and Windows desktop app
cargo install --path paperlink-gui
```

## Quick start

### Desktop app

```sh
cargo run --release -p paperlink-gui
```

1. Open **Create Manuscript**, pick your research codebase and destination parent folder, choose `latex-article` or `typst-article`, and click **Create Manuscript**.
2. Click **Open in Manage Tab**. The app scans the codebase read-only and lists candidate figures, tables, metrics, and files.
3. Check the files you want, adjust categories or output names if needed, and click **Save & Sync**.

### Guided CLI

```sh
paperlink wizard
cd <your-paper-dir>
paperlink select
```

`paperlink wizard` prompts for folders, template, Git setup, and VS Code workspace generation. `paperlink select` scans the linked codebase and lets you toggle files, change categories, rename destinations, save `sync.toml`, and run `sync`.

### Scriptable CLI

```sh
# 1. Create a sibling manuscript repo linked to an existing codebase
paperlink init ../my-study --template latex-article   # or: typst-article

# 2. Pick artifacts interactively (or edit sync.toml directly), then sync
cd my-study-paper
paperlink select
paperlink sync --strict

# 3. Check drift against code_dir, or verify standalone in CI without code_dir
paperlink status --check
paperlink verify --strict

# 4. Watch sync.toml and source directories while experiments run
paperlink watch --debounce-ms 300
```

## CLI reference

| Command | Action |
| :--- | :--- |
| `paperlink wizard [CODE_DIR]` | Interactive setup for codebase path, manuscript destination, and template. |
| `paperlink init [CODE_DIR]` | Create sibling manuscript repo, `.paperlink.local.toml`, and `.code-workspace` (`-i` runs the wizard). |
| `paperlink link <CODE_DIR>` | Update `.paperlink.local.toml` in an existing manuscript repo to point at a local checkout. |
| `paperlink select` | Scan `code_dir` read-only and toggle figures, tables, files, and metrics in `sync.toml` (`--all-files` shows every extension). |
| `paperlink sync` | Copy declared assets, write `results.tex` / `results.typ`, prune stale generated files, and update `MANIFEST.json`. |
| `paperlink status` | Compare `code_dir`, `sync.toml`, and `MANIFEST.json` (`--check` exits `3` on drift; `--json` writes JSON). |
| `paperlink verify` | Check manifest SHA-256 hashes and `.tex` / `.typ` macro and asset references without `code_dir` on disk. |
| `paperlink watch` | Watch `sync.toml` and source parent directories with debounced re-sync; `Ctrl-C` exits `0`. |
| `paperlink template <list\|path\|show>` | List built-in and user templates, print the user template directory, or list files in one template. |

`code_dir` resolution order: `--code <DIR>`, then `PAPERLINK_CODE_DIR`, then `.paperlink.local.toml`.

### Exit codes

| Code | Meaning |
| :---: | :--- |
| `0` | Command succeeded with no drift or verification errors. |
| `1` | Operational error (I/O, invalid config or metrics, missing source, destination collision, path traversal). |
| `2` | Invalid CLI arguments (returned by `clap`). |
| `3` | Policy or check failure (`sync --strict` on dirty, unborn, or non-Git `code_dir`; `status --check` drift; `verify` failure). |

## Configuration

<details>
<summary>Full <code>sync.toml</code> example</summary>

```toml
schema_version = 1

[output]
dir = "generated"          # relative directory inside paper_dir
target = "both"            # "latex" | "typst" | "both"
prune = true               # remove stale files inside output.dir

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"
"outputs/ablation/*.pdf" = "ablation/"

[tables]
"outputs/main_table.tex" = "tab_main.tex"

[files]
"outputs/hyperparams.json" = "hyperparams.json"

[metrics]
sources = ["outputs/metrics.json", "outputs/extra.toml", "outputs/kv.csv"]
key_separator = "_"
latex_file = "results.tex"
typst_file = "results.typ"

[[metrics.csv_tables]]
source = "outputs/per_cohort.csv"
id_column = "cohort"
prefix = "cohort"

[metrics.format.test_auroc]
decimals = 3               # 0.9142 -> "0.914"

[metrics.format.train_accuracy]
percent = true             # 0.9421 -> "94.2\%" (LaTeX) / "94.2%" (Typst)
decimals = 1

[metrics.format.n_samples]
thousands = ","            # 12400 -> "12,400"

[metrics.format.p_value]
scientific = true          # 0.00023 -> "\ensuremath{2.3 \times 10^{-4}}" / "2.3e-4"
decimals = 1

[metrics.format.error_rate]
scientific = true          # 0.00023 -> "\ensuremath{2.3 \times 10^{-2}}\%" / "2.3e-2%"
percent = true
decimals = 1
```

</details>

<details>
<summary>Generated outputs (<code>results.tex</code>, <code>results.typ</code>, <code>MANIFEST.json</code>)</summary>

`generated/results.tex`
```latex
% Auto-generated by paperlink 0.1.0 — do not edit manually.
% Source commit: a1b2c3d4 (clean)
\defres{error_rate}{\ensuremath{2.3 \times 10^{-2}}\%}
\defres{n_samples}{12,400}
\defres{p_value}{\ensuremath{2.3 \times 10^{-4}}}
\defres{test_auroc}{0.914}
\defres{train_accuracy}{94.2\%}
```

`generated/results.typ`
```typst
// Auto-generated by paperlink 0.1.0 — do not edit manually.
// Source commit: a1b2c3d4 (clean)
#let results = (
  error_rate: "2.3e-2%",
  n_samples: "12,400",
  p_value: "2.3e-4",
  test_auroc: "0.914",
  train_accuracy: "94.2%",
)

#let res(key) = {
  if key in results {
    results.at(key)
  } else {
    strong("[MISSING: " + key + "]")
  }
}
```

`generated/MANIFEST.json`
```json
{
  "schema_version": 1,
  "paperlink_version": "0.1.0",
  "synced_at": "2026-12-23T13:45:00Z",
  "git": {
    "commit": "a1b2c3d4e5f6789012345678901234567890abcd",
    "branch": "main",
    "dirty": false,
    "remote_url": "https://github.com/user/my-study.git"
  },
  "metrics_sources": [
    {
      "source": "outputs/metrics.json",
      "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    }
  ],
  "artifacts": [
    {
      "category": "figures",
      "source": "outputs/roc_curve.pdf",
      "dest": "figures/fig_roc.pdf",
      "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      "bytes": 48210
    }
  ]
}
```

</details>

## Agent skills

The repository includes `SKILL.md` folders in [`skills/`](skills/) for Antigravity, Claude Code, Codex, Cursor, and Gemini CLI, plus [`AGENTS.md`](AGENTS.md) for contributors working on `paperlink`.

| File | Purpose |
| :--- | :--- |
| [`skills/paperlink/SKILL.md`](skills/paperlink/SKILL.md) | Run CLI commands, update `sync.toml` (with [`references/sync-toml-schema.md`](skills/paperlink/references/sync-toml-schema.md)), read `--json` output, and resolve exit code `3`. |
| [`skills/paperlink-sync/SKILL.md`](skills/paperlink-sync/SKILL.md) | Sync new experiment outputs into `.tex` or `.typ` files using `\res{}` / `#res()` and pass `verify --strict`. |
| [`AGENTS.md`](AGENTS.md) | Module layout, invariants, MSRV `1.85` rules, and workspace verification commands. |

Copy the skill folders into a global or project-local skills directory:

```sh
cp -r skills/paperlink skills/paperlink-sync ~/.agents/skills/
```

## Guarantees

1. Zero writes in `code_dir`: no command creates, edits, locks (`GIT_OPTIONAL_LOCKS=0`), or deletes files inside the research codebase.
2. Scoped writes during `sync`: `sync` writes and prunes only inside `<paper_dir>/<output.dir>/` and never touches author prose.
3. Strict path and collision checks: sources must canonicalize inside `code_dir`; destinations reject `..`, absolute roots, drive prefixes, symlinks or junctions escaping `paper_dir`, and case-insensitive filename collisions.
4. Deterministic outputs: keys and artifact lists sort lexicographically with `/` separators and `\n` line endings on every OS; unchanged files keep their modification times.
5. Safe Rust: `#![forbid(unsafe_code)]` across both crates, zero `.unwrap()` outside tests, and zero C dependencies in the CLI.

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) for development setup and checks. Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
