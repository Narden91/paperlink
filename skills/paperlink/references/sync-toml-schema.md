# `sync.toml` and `MANIFEST.json` Reference

## `sync.toml` Full Schema

```toml
schema_version = 1

[output]
dir = "generated"          # Relative directory inside paper_dir (no `..`, no absolute paths)
target = "latex"           # "latex" | "typst" | "both"
prune = true               # Delete stale files inside output.dir not declared here

[figures]
# Exact file: mapped under <output.dir>/figures/
"outputs/roc_curve.pdf" = "fig_roc.pdf"
# Glob rule: destination must be "", ".", or end with "/"
"outputs/ablation/*.pdf" = "ablation/"
# Recursive glob preserves nested subdirectories after the longest non-glob prefix
"outputs/sweeps/**/*.pdf" = "sweeps/"

[tables]
# Mapped under <output.dir>/tables/
"outputs/main_table.tex" = "tab_main.tex"

[files]
# Mapped directly under <output.dir>/
"outputs/hyperparams.json" = "hyperparams.json"

[metrics]
sources = ["outputs/metrics.json", "outputs/extra.toml", "outputs/kv.csv"]
key_separator = "_"
latex_file = "results.tex"
typst_file = "results.typ"

# Wide multi-column CSV indexed by id_column -> <prefix>_<id>_<column>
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

[metrics.format.raw_formula]
raw = true                 # Skip LaTeX escaping for trusted math expressions
```

## Validation Constraints

- **Allowed metric key characters**: ASCII alphanumeric plus `_`, `-`, `.`.
- **Duplicate metric keys**: Rejected across all metric sources and CSV tables.
- **Plain `.csv` in `metrics.sources`**: Must have 2 columns (`key,value`). Optional header (`key,value`, `metric,value`, `name,value`, or `*,val`) is skipped.
- **Reserved destinations**: `MANIFEST.json`, `metrics.latex_file`, and `metrics.typst_file` cannot collide with `[figures]`, `[tables]`, `[files]`, or each other.
- **Path safety**: Source paths must canonicalize inside `code_dir` (symlinks escaping `code_dir` are rejected). Destination paths reject `..`, absolute roots, drive prefixes, and symlinks inside `output.dir`.

## LaTeX and Typst Usage

### LaTeX (`main.tex` / `sections/*.tex`)

```latex
\IfFileExists{generated/results.tex}{\input{generated/results.tex}}{}
% In prose:
We evaluated \res{n_samples} subjects (AUROC \res{test_auroc}).
\includegraphics[width=\linewidth]{generated/figures/fig_roc}
\input{generated/tables/tab_main}
```

### Typst (`main.typ`)

```typst
#import "generated/results.typ": results, res

We evaluated #res("n_samples") subjects (AUROC #results.test_auroc).
#image("generated/figures/fig_roc.pdf", width: 85%)
```

## `MANIFEST.json` Fields

- `schema_version`: `1`
- `paperlink_version`: binary version string
- `synced_at`: UTC RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`)
- `git`: `{ commit, branch, dirty, remote_url }` with credentials stripped, or `null` if non-Git
- `metrics_sources`: sorted list of `{ source, sha256 }`
- `artifacts`: sorted list of `{ category, source, dest, sha256, bytes }`
