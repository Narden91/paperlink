<div align="center">

# paperlink

**Link a read-only scientific research codebase to a separate LaTeX or Typst manuscript repository.**

*Zero files added to your code repo. Cryptographic SHA-256 provenance. Single-binary CLI, interactive wizard, native Linux & Windows desktop app, and ready-to-use LLM agent skills.*

[![Rust MSRV](https://img.shields.io/badge/Rust-1.85%2B-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Unsafe Forbidden](https://img.shields.io/badge/unsafe-forbidden-24794e)](#core-guarantees)
[![Targets](https://img.shields.io/badge/Manuscripts-LaTeX%20%7C%20Typst-1c5cb0)](#quick-start)
[![Desktop App](https://img.shields.io/badge/Desktop%20App-Linux%20%7C%20Windows-3b82f6)](#desktop-app-linux--windows)
[![License](https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-blue)](LICENSE-MIT)

[Desktop App](#desktop-app-linux--windows) · [Quick Start](#quick-start) · [LLM Agent Skills](#llm-agent-skills) · [CLI Reference](#cli-reference) · [Configuration](#configuration) · [Guarantees](#core-guarantees)

</div>

---

## How It Works

`paperlink` pulls declared figures, tables, data files, and scalar metrics from your research codebase into `<paper_dir>/generated/`, generates deterministic LaTeX (`\res{key}`) and Typst (`#res("key")`) macros, and records exact Git commit SHAs and SHA-256 digests in `generated/MANIFEST.json`.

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

---

## Desktop App (Linux & Windows)

Use **`paperlink-gui`** for visual setup with native OS folder pickers (Win32 on Windows, `xdg-desktop-portal` on Linux), live path previews, Light & Dark modes, and one-click `Sync`, `Status`, `Verify`, and `Link`.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshots/gui-create-light.png" alt="paperlink-gui Create Manuscript tab in Light mode" />
      <p align="center"><sub><strong>Create Manuscript (Light Mode)</strong> — Browse codebase &amp; destination folders, preview exact output paths, and pick a LaTeX or Typst template.</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/gui-manage-dark.png" alt="paperlink-gui Manage Manuscript tab in Dark mode" />
      <p align="center"><sub><strong>Manage Manuscript (Dark Mode)</strong> — Inspect linked rules, run <code>Sync</code>, <code>Status</code>, <code>Verify</code>, or re-link a local checkout with color-coded logs.</sub></p>
    </td>
  </tr>
</table>

---

## Why `paperlink`?

| | Capability | What It Gives You |
| :--- | :--- | :--- |
| **Read-Only Codebase** | Zero writes inside `code_dir` | Keeps experiment repositories clean—no manuscript files, hooks, or Git locks (`GIT_OPTIONAL_LOCKS=0`). |
| **Zero Hardcoded Numbers** | JSON, TOML, CSV → `\res{}` / `res()` | Format decimals, percentages, thousands separators, and scientific notation once in `sync.toml`. |
| **Tamper-Evident Provenance** | `generated/MANIFEST.json` | Records source Git commit, sanitized remote URL, and streaming 64 KiB SHA-256 digest per file. |
| **Standalone CI Checks** | `paperlink verify --strict` | Runs in CI or on co-author machines **without** `code_dir` on disk; detects manual edits and broken keys. |
| **Fast Incremental Sync** | Hash-checked atomic writes | Skips unchanged files so `latexmk` and `typst` keep build caches warm; prunes stale files cleanly. |
| **Agent-Ready Design** | `--json` output + bundled `skills/` | Structured JSON diagnostics and exit codes (`0`/`1`/`2`/`3`) built for automated coding agents. |

---

## Installation

Requires Rust **1.85+** (`edition = "2024"`). Prebuilt binaries (including `paperlink`, `paperlink-gui`, and `skills/`) are also packaged on GitHub Releases for tagged `v*.*.*` versions.

```sh
# Install the single-binary CLI (zero C dependencies)
cargo install --path .

# Install the Linux & Windows desktop app
cargo install --path paperlink-gui
```

---

## Quick Start

### 1. Desktop App (Easiest)

```sh
cargo run --release -p paperlink-gui
# or launch the installed `paperlink-gui` binary directly
```

1. Select your **Research Codebase** folder.
2. Select the **Manuscript Destination** folder where the new manuscript directory will be created.
3. Choose a **Manuscript Template** (`latex-article`, `typst-article`, or a custom user template) and click **Create Manuscript**.

### 2. Interactive CLI Wizard

```sh
paperlink wizard
# equivalent to: paperlink init --interactive
```

Prompts step-by-step for codebase folder, destination parent folder, manuscript folder name, template number, Git/workspace options, and optional initial sync.

### 3. Scriptable CLI

```sh
# 1. Create a sibling manuscript attached to an existing codebase
paperlink init ../my-study --template latex-article   # or: typst-article

# 2. Edit my-study-paper/sync.toml, then pull artifacts & macros
cd my-study-paper
paperlink sync --strict

# 3. Check drift against code_dir, or verify standalone in CI
paperlink status --check
paperlink verify --strict

# 4. Watch code_dir and re-sync automatically while running experiments
paperlink watch --debounce-ms 300
```

---

## LLM Agent Skills

`paperlink` includes portable `SKILL.md` packages in [`skills/`](skills/) (compatible with **Antigravity**, **Claude Code**, **Codex**, **Cursor**, and **Gemini CLI**) plus a repository guide in [`AGENTS.md`](AGENTS.md).

| Skill / Guide | Path | Purpose |
| :--- | :--- | :--- |
| **`paperlink`** | [`skills/paperlink/SKILL.md`](skills/paperlink/SKILL.md) | Operate CLI commands, edit `sync.toml` (with progressive-disclosure [`references/sync-toml-schema.md`](skills/paperlink/references/sync-toml-schema.md)), read `--json` output, and resolve exit code `3`. |
| **`paperlink-sync`** | [`skills/paperlink-sync/SKILL.md`](skills/paperlink-sync/SKILL.md) | Sync new experiment figures/metrics into LaTeX or Typst prose using `\res{}` / `#res()` with zero hardcoded numbers and strict verification. |
| **`AGENTS.md`** | [`AGENTS.md`](AGENTS.md) | Architecture map, invariants, MSRV 1.85 constraints, and workspace checks for agents developing `paperlink` itself. |

### Installing the Skills

Copy the skill folders into your agent's global or project skills directory:

```sh
# Global skills folder (example for .agents/skills)
cp -r skills/paperlink skills/paperlink-sync ~/.agents/skills/

# Or project-local inside a manuscript repository
mkdir -p .agents/skills
cp -r /path/to/paperlink/skills/* .agents/skills/
```

Release archives (`paperlink-v*.tar.gz` / `.zip`) include the `skills/` folder directly alongside the binaries.

---

## CLI Reference

| Command | Summary |
| :--- | :--- |
| `paperlink wizard [CODE_DIR]` | Guided interactive setup for codebase folder, manuscript destination, and template. |
| `paperlink init [CODE_DIR]` | Create sibling manuscript repo, `.paperlink.local.toml`, and `.code-workspace` (`-i` for interactive). |
| `paperlink link <CODE_DIR>` | Point `.paperlink.local.toml` in an existing manuscript repo at a local codebase checkout. |
| `paperlink sync` | Copy figures/tables/files, render `results.tex`/`results.typ`, prune stale outputs, update `MANIFEST.json`. |
| `paperlink status` | Classify Git and artifact drift (`--check` exits `3` on drift, `--json` prints structured output). |
| `paperlink verify` | Check manifest SHA-256 hashes and comment-aware `.tex`/`.typ` macro and asset references without `code_dir`. |
| `paperlink watch` | Watch `sync.toml` and source parent directories with debounced re-sync and clean `Ctrl-C` exit (`0`). |
| `paperlink template <list\|path\|show>` | List built-in & user templates, print the user template directory, or show files in a template. |

`code_dir` resolution order: `--code <DIR>` > `PAPERLINK_CODE_DIR` > `.paperlink.local.toml`.

### Exit Codes

| Code | Meaning |
| :---: | :--- |
| **`0`** | Success; no drift or verification failures. |
| **`1`** | Operational error (I/O, invalid config/metrics, missing source, destination collision, path traversal). |
| **`2`** | Invalid CLI arguments (returned by `clap`). |
| **`3`** | Policy or verification failure (`sync --strict` on dirty/unborn/non-Git repo, `status --check` drift, `verify` failure). |

---

## Configuration

<details>
<summary><strong>Full <code>sync.toml</code> Example (Figures, Globs, Tables, Files, JSON/TOML/CSV Metrics &amp; Formatting)</strong></summary>

```toml
schema_version = 1

[output]
dir = "generated"          # relative path inside paper_dir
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
```

</details>

<details>
<summary><strong>Generated Outputs (<code>results.tex</code>, <code>results.typ</code>, <code>MANIFEST.json</code>)</strong></summary>

**`generated/results.tex`**
```latex
% Auto-generated by paperlink 0.1.0 — do not edit manually.
% Source commit: a1b2c3d4 (clean)
\defres{n_samples}{12,400}
\defres{p_value}{\ensuremath{2.3 \times 10^{-4}}}
\defres{test_auroc}{0.914}
\defres{train_accuracy}{94.2\%}
```

**`generated/results.typ`**
```typst
// Auto-generated by paperlink 0.1.0 — do not edit manually.
// Source commit: a1b2c3d4 (clean)
#let results = (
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

**`generated/MANIFEST.json`**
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

---

## Core Guarantees

1. **Zero writes in `code_dir`**: No command creates, edits, locks, or deletes files inside the research codebase.
2. **Scoped writes during `sync`**: Writes only inside `<paper_dir>/<output.dir>/` and never edits author prose.
3. **Strict path boundaries**: Source files must canonicalize inside `code_dir`; destination paths reject `..`, absolute roots, drive prefixes, and escaping symlinks or junctions.
4. **Deterministic output**: Keys and file lists sort lexicographically with `/` separators and `\n` line endings on every OS.
5. **Memory safety**: Crate-wide `#![forbid(unsafe_code)]`, zero `.unwrap()` outside tests, and zero C dependencies in the CLI.

---

## Contributing & License

See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) for development setup and workspace checks.

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
