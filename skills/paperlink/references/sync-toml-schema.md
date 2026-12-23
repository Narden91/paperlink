# `sync.toml` and `MANIFEST.json` reference

## Full `sync.toml` schema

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

[metrics.format.error_rate]
scientific = true          # 0.00023 -> "\ensuremath{2.3 \times 10^{-2}}\%" / "2.3e-2%"
percent = true
decimals = 1

[metrics.format.raw_formula]
raw = true                 # Skip LaTeX escaping for trusted math expressions
```

## Validation rules

- Allowed metric key characters: ASCII alphanumeric plus `_`, `-`, and `.`.
- Duplicate metric keys fail across all metric sources and CSV tables.
- Plain `.csv` files in `metrics.sources` must have 2 columns (`key,value`). Optional header rows (`key,value`, `metric,value`, `name,value`, or `*,val`) are skipped.
- Reserved destinations (`MANIFEST.json`, `metrics.latex_file`, `metrics.typst_file`) and destination paths across `[figures]`, `[tables]`, and `[files]` reject case-insensitive collisions on every OS.
- Source paths must resolve to regular files inside `code_dir`; symlinks or junctions escaping `code_dir` are rejected. Destination paths reject `..`, absolute roots, drive prefixes, and symlinks inside `output.dir`.

## LaTeX and Typst usage

### LaTeX (`main.tex` and `sections/*.tex`)

`paperlink verify` scans `\res{key}`, `\includegraphics[...]{path}`, `\input{path}`, and `\include{path}` while skipping `%` comments.

```latex
\IfFileExists{generated/results.tex}{\input{generated/results.tex}}{}
% In prose:
We evaluated \res{n_samples} subjects (AUROC \res{test_auroc}).
\includegraphics[width=\linewidth]{generated/figures/fig_roc}
\input{generated/tables/tab_main}
```

### Typst (`main.typ` and subdirectories)

`paperlink verify` scans `#res("key")`, `results.at("key")`, `results.<key>`, `#image(...)`, `#import "..."`, and `#include "..."`. It resolves both project-root paths (`/generated/...`) and file-relative paths (`../generated/...`), while skipping `//` comments, nested `/* ... */` comments, raw backtick blocks, and code string literals.

```typst
#import "generated/results.typ": results, res

We evaluated #res("n_samples") subjects (AUROC #results.test_auroc).
#image("generated/figures/fig_roc.pdf", width: 85%)
```

## `MANIFEST.json` fields

- `schema_version`: `1`
- `paperlink_version`: binary version string
- `synced_at`: UTC RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`)
- `git`: `{ commit, branch, dirty, remote_url }` with credentials stripped, or `null` if non-Git
- `metrics_sources`: sorted list of `{ source, sha256 }`
- `artifacts`: sorted list of `{ category, source, dest, sha256, bytes }`
