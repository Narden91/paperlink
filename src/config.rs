//! Configuration schemas (`sync.toml`, `.paperlink.local.toml`), manuscript root
//! discovery, and path boundary validation.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{PaperlinkError, Result};

/// Tracked configuration file inside the manuscript repository.
pub const SYNC_TOML: &str = "sync.toml";
/// Gitignored machine-local link file inside the manuscript repository.
pub const LOCAL_CONFIG_TOML: &str = ".paperlink.local.toml";
/// Environment variable overriding `.paperlink.local.toml`.
pub const CODE_DIR_ENV_VAR: &str = "PAPERLINK_CODE_DIR";
/// Supported configuration schema version.
pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;
/// Filename of the generated manifest inside `<paper_dir>/<output.dir>`.
pub const MANIFEST_FILENAME: &str = "MANIFEST.json";

/// Parsed contents of `sync.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncConfig {
    /// Schema version (must equal `1`).
    pub schema_version: u32,
    /// Output directory and target format settings.
    #[serde(default)]
    pub output: OutputConfig,
    /// Figure copy/glob rules (`source -> dest` under `<output.dir>/figures/`).
    #[serde(default)]
    pub figures: BTreeMap<String, String>,
    /// Table copy/glob rules (`source -> dest` under `<output.dir>/tables/`).
    #[serde(default)]
    pub tables: BTreeMap<String, String>,
    /// Arbitrary file copy/glob rules (`source -> dest` directly under `<output.dir>/`).
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Scalar metrics extraction and formatting settings.
    #[serde(default)]
    pub metrics: MetricsConfig,
}

/// `[output]` section of `sync.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfig {
    /// Relative output directory inside the manuscript repo (default `"generated"`).
    #[serde(default = "default_output_dir")]
    pub dir: PathBuf,
    /// Rendered metric output target (`"latex"`, `"typst"`, or `"both"`).
    #[serde(default)]
    pub target: OutputTarget,
    /// Remove files inside `output.dir` no longer declared in `sync.toml`.
    #[serde(default = "default_true")]
    pub prune: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            dir: default_output_dir(),
            target: OutputTarget::default(),
            prune: true,
        }
    }
}

/// Manuscript macro output target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputTarget {
    /// Emit `results.tex` only.
    #[default]
    Latex,
    /// Emit `results.typ` only.
    Typst,
    /// Emit both `results.tex` and `results.typ`.
    Both,
}

impl OutputTarget {
    /// Returns `true` if LaTeX output should be produced.
    #[must_use]
    pub const fn includes_latex(self) -> bool {
        matches!(self, Self::Latex | Self::Both)
    }

    /// Returns `true` if Typst output should be produced.
    #[must_use]
    pub const fn includes_typst(self) -> bool {
        matches!(self, Self::Typst | Self::Both)
    }
}

/// `[metrics]` section of `sync.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsConfig {
    /// List of metric source files (`.json`, `.toml`, `.csv`) relative to `code_dir`.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Separator used when flattening nested keys (default `"_"`).
    #[serde(default = "default_key_separator")]
    pub key_separator: String,
    /// Relative path inside `output.dir` for LaTeX macros (default `"results.tex"`).
    #[serde(default = "default_latex_file")]
    pub latex_file: String,
    /// Relative path inside `output.dir` for Typst dictionary (default `"results.typ"`).
    #[serde(default = "default_typst_file")]
    pub typst_file: String,
    /// Optional multi-column CSV table metric rules.
    #[serde(default)]
    pub csv_tables: Vec<CsvTableRule>,
    /// Optional per-key formatting rules.
    #[serde(default)]
    pub format: BTreeMap<String, MetricFormatRule>,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            key_separator: default_key_separator(),
            latex_file: default_latex_file(),
            typst_file: default_typst_file(),
            csv_tables: Vec::new(),
            format: BTreeMap::new(),
        }
    }
}

/// `[[metrics.csv_tables]]` entry for wide CSV files indexed by an ID column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CsvTableRule {
    /// CSV path relative to `code_dir`.
    pub source: String,
    /// Column name whose value identifies each row in generated metric keys.
    pub id_column: String,
    /// Optional key prefix prepended before the row ID.
    #[serde(default)]
    pub prefix: Option<String>,
}

/// `[metrics.format.<key>]` formatting options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricFormatRule {
    /// Decimal places for numeric rounding.
    #[serde(default)]
    pub decimals: Option<usize>,
    /// Multiply numeric value by 100 and append `%` (or `\%` in LaTeX).
    #[serde(default)]
    pub percent: bool,
    /// Insert thousands separator into non-scientific integer parts (for example `","`).
    #[serde(default)]
    pub thousands: Option<String>,
    /// Render numeric value in scientific notation.
    #[serde(default)]
    pub scientific: bool,
    /// Skip LaTeX escaping for trusted math expressions.
    #[serde(default)]
    pub raw: bool,
}

/// Parsed contents of `.paperlink.local.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalConfig {
    /// Path to `code_dir` (relative to manuscript root or absolute).
    pub code_dir: String,
}

fn default_output_dir() -> PathBuf {
    PathBuf::from("generated")
}

fn default_true() -> bool {
    true
}

fn default_key_separator() -> String {
    "_".to_owned()
}

fn default_latex_file() -> String {
    "results.tex".to_owned()
}

fn default_typst_file() -> String {
    "results.typ".to_owned()
}

/// Locate the manuscript root containing `sync.toml`.
pub fn find_paper_root(explicit: Option<&Path>, cwd: &Path) -> Result<PathBuf> {
    if let Some(dir) = explicit {
        let resolved = if dir.is_absolute() {
            dir.to_path_buf()
        } else {
            cwd.join(dir)
        };
        if resolved.join(SYNC_TOML).is_file() {
            return Ok(strip_verbatim_prefix(
                &fs::canonicalize(&resolved).map_err(|e| PaperlinkError::io(&resolved, e))?,
            ));
        }
        return Err(PaperlinkError::PaperRootNotFound { start: resolved });
    }

    let mut current = cwd.to_path_buf();
    loop {
        if current.join(SYNC_TOML).is_file() {
            return Ok(strip_verbatim_prefix(
                &fs::canonicalize(&current).map_err(|e| PaperlinkError::io(&current, e))?,
            ));
        }
        if !current.pop() {
            return Err(PaperlinkError::PaperRootNotFound {
                start: cwd.to_path_buf(),
            });
        }
    }
}

/// Load and validate `<paper_dir>/sync.toml`.
pub fn load_sync_config(paper_dir: &Path) -> Result<SyncConfig> {
    let path = paper_dir.join(SYNC_TOML);
    let raw = fs::read_to_string(&path).map_err(|e| PaperlinkError::io(&path, e))?;
    let mut cfg: SyncConfig = toml::from_str(&raw).map_err(|e| PaperlinkError::ConfigParse {
        path: path.clone(),
        message: e.to_string(),
    })?;

    if cfg.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(PaperlinkError::UnsupportedSchemaVersion {
            found: cfg.schema_version,
            expected: SUPPORTED_SCHEMA_VERSION,
        });
    }

    let clean_output_dir = validate_relative_path(&cfg.output.dir)?;
    if clean_output_dir.as_os_str().is_empty() {
        return Err(PaperlinkError::PathTraversal {
            path: cfg.output.dir,
            reason: "output.dir must name a subdirectory inside the manuscript root".to_owned(),
        });
    }
    cfg.output.dir = clean_output_dir;

    let clean_latex = validate_relative_path(Path::new(&cfg.metrics.latex_file))?;
    if clean_latex.as_os_str().is_empty() {
        return Err(PaperlinkError::ConfigParse {
            path: path.clone(),
            message: "metrics.latex_file must not be empty".to_owned(),
        });
    }
    cfg.metrics.latex_file = path_to_slash_string(&clean_latex);

    let clean_typst = validate_relative_path(Path::new(&cfg.metrics.typst_file))?;
    if clean_typst.as_os_str().is_empty() {
        return Err(PaperlinkError::ConfigParse {
            path,
            message: "metrics.typst_file must not be empty".to_owned(),
        });
    }
    cfg.metrics.typst_file = path_to_slash_string(&clean_typst);

    if cfg.output.target.includes_latex()
        && cfg
            .metrics
            .latex_file
            .eq_ignore_ascii_case(MANIFEST_FILENAME)
    {
        return Err(PaperlinkError::DestinationCollision {
            dest: PathBuf::from(MANIFEST_FILENAME),
            first: PathBuf::from(MANIFEST_FILENAME),
            second: PathBuf::from("metrics.latex_file"),
        });
    }
    if cfg.output.target.includes_typst()
        && cfg
            .metrics
            .typst_file
            .eq_ignore_ascii_case(MANIFEST_FILENAME)
    {
        return Err(PaperlinkError::DestinationCollision {
            dest: PathBuf::from(MANIFEST_FILENAME),
            first: PathBuf::from(MANIFEST_FILENAME),
            second: PathBuf::from("metrics.typst_file"),
        });
    }
    if cfg.output.target == OutputTarget::Both
        && cfg
            .metrics
            .latex_file
            .eq_ignore_ascii_case(&cfg.metrics.typst_file)
    {
        return Err(PaperlinkError::DestinationCollision {
            dest: PathBuf::from(&cfg.metrics.latex_file),
            first: PathBuf::from("metrics.latex_file"),
            second: PathBuf::from("metrics.typst_file"),
        });
    }

    Ok(cfg)
}

/// Load `.paperlink.local.toml` if present in `paper_dir`.
pub fn load_local_config(paper_dir: &Path) -> Result<Option<LocalConfig>> {
    let path = paper_dir.join(LOCAL_CONFIG_TOML);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| PaperlinkError::io(&path, e))?;
    let cfg: LocalConfig = toml::from_str(&raw).map_err(|e| PaperlinkError::ConfigParse {
        path,
        message: e.to_string(),
    })?;
    Ok(Some(cfg))
}

/// Serialize and write `.paperlink.local.toml` inside `paper_dir`.
pub fn write_local_config(paper_dir: &Path, code_dir_value: &str) -> Result<PathBuf> {
    let cfg = LocalConfig {
        code_dir: code_dir_value.to_owned(),
    };
    let mut rendered = toml::to_string_pretty(&cfg).map_err(|e| PaperlinkError::ConfigParse {
        path: paper_dir.join(LOCAL_CONFIG_TOML),
        message: e.to_string(),
    })?;
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    let path = paper_dir.join(LOCAL_CONFIG_TOML);
    crate::hash::atomic_write_bytes(&path, rendered.as_bytes())?;
    Ok(path)
}

/// Resolve `code_dir` using precedence: `--code` > `env_override` > `.paperlink.local.toml`.
///
/// Environment overrides are passed explicitly so tests never mutate process state.
pub fn resolve_code_dir(
    paper_dir: &Path,
    cli_override: Option<&Path>,
    env_override: Option<&str>,
) -> Result<PathBuf> {
    let cwd = std::env::current_dir().map_err(PaperlinkError::io_plain)?;
    resolve_code_dir_from(paper_dir, &cwd, cli_override, env_override)
}

/// Resolve `code_dir` using precedence `--code` > `env_override` > `.paperlink.local.toml`,
/// resolving relative CLI or environment paths against `cwd`.
pub fn resolve_code_dir_from(
    paper_dir: &Path,
    cwd: &Path,
    cli_override: Option<&Path>,
    env_override: Option<&str>,
) -> Result<PathBuf> {
    let raw_path = if let Some(cli) = cli_override {
        if cli.is_absolute() {
            cli.to_path_buf()
        } else {
            cwd.join(cli)
        }
    } else if let Some(env_val) = env_override.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(env_val);
        if p.is_absolute() { p } else { cwd.join(p) }
    } else if let Some(local) = load_local_config(paper_dir)? {
        let p = PathBuf::from(&local.code_dir);
        if p.is_absolute() {
            p
        } else {
            paper_dir.join(p)
        }
    } else {
        return Err(PaperlinkError::CodeDirUnconfigured {
            paper_dir: paper_dir.to_path_buf(),
        });
    };

    if !raw_path.is_dir() {
        return Err(PaperlinkError::CodeDirNotFound { path: raw_path });
    }

    let canonical = fs::canonicalize(&raw_path).map_err(|e| PaperlinkError::io(&raw_path, e))?;
    Ok(canonical)
}

/// Validate that a relative path stays inside its base directory (no absolute path,
/// drive prefix, root dir, or `..` component).
pub fn validate_relative_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        return Err(PaperlinkError::PathTraversal {
            path: path.to_path_buf(),
            reason: "absolute paths are not allowed".to_owned(),
        });
    }

    // Reject rooted paths on all platforms.
    let raw_str = path.to_string_lossy();
    if raw_str.starts_with('/') || raw_str.starts_with('\\') {
        return Err(PaperlinkError::PathTraversal {
            path: path.to_path_buf(),
            reason: "rooted paths are not allowed".to_owned(),
        });
    }

    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let part_str = part.to_string_lossy();
                // Guard against cross-platform backslash-separated `..` and drive-prefix segments.
                for sub in part_str.split('\\') {
                    if sub == ".." {
                        return Err(PaperlinkError::PathTraversal {
                            path: path.to_path_buf(),
                            reason: "parent directory (`..`) component is not allowed".to_owned(),
                        });
                    }
                    if is_drive_prefix_segment(sub) {
                        return Err(PaperlinkError::PathTraversal {
                            path: path.to_path_buf(),
                            reason: "drive-prefixed paths are not allowed".to_owned(),
                        });
                    }
                    if !sub.is_empty() && sub != "." {
                        clean.push(sub);
                    }
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(PaperlinkError::PathTraversal {
                    path: path.to_path_buf(),
                    reason: "parent directory (`..`) component is not allowed".to_owned(),
                });
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(PaperlinkError::PathTraversal {
                    path: path.to_path_buf(),
                    reason: "root or drive prefix is not allowed".to_owned(),
                });
            }
        }
    }

    Ok(clean)
}

/// Validate that `candidate` exists inside `canonical_code_dir` after resolving
/// symlinks and relative segments.
pub fn validate_source_within(canonical_code_dir: &Path, candidate: &Path) -> Result<PathBuf> {
    if !candidate.exists() {
        return Err(PaperlinkError::MissingSource {
            path: candidate.to_path_buf(),
        });
    }

    let canonical_source =
        fs::canonicalize(candidate).map_err(|e| PaperlinkError::io(candidate, e))?;

    if !canonical_source.starts_with(canonical_code_dir) {
        return Err(PaperlinkError::PathTraversal {
            path: candidate.to_path_buf(),
            reason: format!(
                "resolved path {} escapes code_dir {}",
                canonical_source.display(),
                canonical_code_dir.display()
            ),
        });
    }

    Ok(canonical_source)
}

/// Return `true` if a path segment starts with a Windows drive designator (e.g., `C:` or `C:foo`).
#[must_use]
pub fn is_drive_prefix_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Return `true` if `name` is a safe single directory name (no slashes, `.`, `..`, or drive prefix).
#[must_use]
pub fn is_valid_single_dir_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\'])
        || is_drive_prefix_segment(name)
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// Derive a default study slug from a cleaned codebase directory path.
#[must_use]
pub fn default_study_name(clean_code: &Path) -> String {
    clean_code
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "study".to_owned())
}

/// Resolve `candidate` step-by-step against the filesystem (canonicalizing existing
/// prefixes before evaluating `..` so symlinks + `..` cannot bypass the boundary),
/// reject any result inside `canonical_code`, and return a normalized `..`-free path.
pub fn ensure_outside_code_dir(canonical_code: &Path, candidate: &Path) -> Result<PathBuf> {
    let cwd = std::env::current_dir().map_err(PaperlinkError::io_plain)?;
    ensure_outside_code_dir_from(canonical_code, &cwd, candidate)
}

/// Variant of [`ensure_outside_code_dir`] resolving relative candidates against `base_dir`.
pub fn ensure_outside_code_dir_from(
    canonical_code: &Path,
    base_dir: &Path,
    candidate: &Path,
) -> Result<PathBuf> {
    let abs_candidate = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base_dir.join(candidate)
    };

    let mut resolved = PathBuf::new();
    for comp in abs_candidate.components() {
        match comp {
            Component::Prefix(p) => resolved.push(p.as_os_str()),
            Component::RootDir => resolved.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::Normal(part) => {
                resolved.push(part);
                if resolved.exists() {
                    resolved = fs::canonicalize(&resolved)
                        .map_err(|e| PaperlinkError::io(&resolved, e))?;
                }
            }
            Component::ParentDir => {
                if resolved.exists() {
                    resolved = fs::canonicalize(&resolved)
                        .map_err(|e| PaperlinkError::io(&resolved, e))?;
                }
                if matches!(
                    resolved.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    resolved.pop();
                }
            }
        }
    }

    if resolved.exists() {
        resolved = fs::canonicalize(&resolved).map_err(|e| PaperlinkError::io(&resolved, e))?;
    }

    if resolved.starts_with(canonical_code) {
        return Err(PaperlinkError::PathTraversal {
            path: candidate.to_path_buf(),
            reason: "target path must not reside inside code_dir".to_owned(),
        });
    }

    Ok(strip_verbatim_prefix(&resolved))
}

/// Verify that every existing component of `canonical_base.join(rel)` stays inside
/// `canonical_base` without crossing symlinks or escaping junctions (used by standalone `verify`).
pub fn validate_path_within_dir(canonical_base: &Path, rel: &Path) -> Result<()> {
    validate_components_within(canonical_base, None, rel)
}

/// Verify that every existing path component of `base.join(rel)` stays inside `canonical_base`,
/// contains no symlinks or junctions escaping `canonical_base`, and never enters `canonical_code`.
pub fn validate_dest_within(
    canonical_base: &Path,
    canonical_code: &Path,
    rel: &Path,
) -> Result<()> {
    if canonical_base.starts_with(canonical_code) {
        return Err(PaperlinkError::PathTraversal {
            path: canonical_base.to_path_buf(),
            reason: "destination base resides inside code_dir".to_owned(),
        });
    }
    validate_components_within(canonical_base, Some(canonical_code), rel)
}

fn validate_components_within(
    canonical_base: &Path,
    forbidden_code: Option<&Path>,
    rel: &Path,
) -> Result<()> {
    let mut cursor = canonical_base.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            return Err(PaperlinkError::PathTraversal {
                path: rel.to_path_buf(),
                reason: "destination must contain only normal path components".to_owned(),
            });
        };
        cursor.push(part);

        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(PaperlinkError::PathTraversal {
                        path: cursor,
                        reason: "symlinks are not allowed inside destination output path"
                            .to_owned(),
                    });
                }
                let canonical =
                    fs::canonicalize(&cursor).map_err(|e| PaperlinkError::io(&cursor, e))?;
                let enters_code = forbidden_code.is_some_and(|code| canonical.starts_with(code));
                if !canonical.starts_with(canonical_base) || enters_code {
                    return Err(PaperlinkError::PathTraversal {
                        path: cursor,
                        reason: format!(
                            "destination path {} escapes allowed boundary {}",
                            canonical.display(),
                            canonical_base.display()
                        ),
                    });
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => return Err(PaperlinkError::io(&cursor, err)),
        }
    }

    Ok(())
}

/// Format a path using forward slashes (`/`) on all operating systems.
#[must_use]
pub fn path_to_slash_string(path: &Path) -> String {
    let stripped = strip_verbatim_prefix(path);
    stripped.to_string_lossy().replace('\\', "/")
}

/// Remove the Windows `\\?\` verbatim path prefix when safe for display or config files.
#[must_use]
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
        path.to_path_buf()
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Compute a relative path from `from_dir` to `to_dir` using `/` separators when both
/// share a root/drive prefix, or an absolute `/` path otherwise.
#[must_use]
pub fn compute_relative_or_absolute(from_dir: &Path, to_dir: &Path) -> String {
    let from = strip_verbatim_prefix(from_dir);
    let to = strip_verbatim_prefix(to_dir);

    let from_comps: Vec<_> = from.components().collect();
    let to_comps: Vec<_> = to.components().collect();

    // If roots or Windows drive prefixes differ, fall back to absolute path.
    let same_root = match (from_comps.first(), to_comps.first()) {
        (Some(Component::Prefix(a)), Some(Component::Prefix(b))) => a == b,
        (Some(Component::RootDir), Some(Component::RootDir)) => true,
        (Some(Component::Prefix(_)), _) | (_, Some(Component::Prefix(_))) => false,
        _ => true,
    };

    if !same_root {
        return path_to_slash_string(&to);
    }

    let mut common = 0usize;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }

    let mut parts: Vec<String> = Vec::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            parts.push("..".to_owned());
        }
    }
    for comp in &to_comps[common..] {
        if let Component::Normal(seg) = comp {
            parts.push(seg.to_string_lossy().into_owned());
        }
    }

    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parses_full_sync_toml() {
        let dir = TempDir::new().unwrap();
        let toml_text = r#"
schema_version = 1

[output]
dir = "generated"
target = "both"
prune = true

[figures]
"outputs/roc.pdf" = "fig_roc.pdf"

[tables]
"outputs/main.tex" = "tab_main.tex"

[files]
"outputs/params.json" = "params.json"

[metrics]
sources = ["outputs/metrics.json"]
key_separator = "_"
latex_file = "results.tex"
typst_file = "results.typ"

[[metrics.csv_tables]]
source = "outputs/cohorts.csv"
id_column = "cohort"
prefix = "cohort"

[metrics.format.test_auroc]
decimals = 3

[metrics.format.train_acc]
percent = true
decimals = 1
"#;
        fs::write(dir.path().join(SYNC_TOML), toml_text).unwrap();

        let cfg = load_sync_config(dir.path()).unwrap();
        assert_eq!(cfg.schema_version, 1);
        assert_eq!(cfg.output.target, OutputTarget::Both);
        assert_eq!(
            cfg.figures.get("outputs/roc.pdf").map(String::as_str),
            Some("fig_roc.pdf")
        );
        assert_eq!(cfg.metrics.csv_tables.len(), 1);
        assert!(cfg.metrics.format["train_acc"].percent);
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        assert!(validate_relative_path(Path::new("../escape.pdf")).is_err());
        assert!(validate_relative_path(Path::new("a/../../escape.pdf")).is_err());
        assert!(validate_relative_path(Path::new("/etc/passwd")).is_err());
        assert!(validate_relative_path(Path::new(r"a\..\escape.pdf")).is_err());
        assert!(validate_relative_path(Path::new("C:/escape.pdf")).is_err());
        assert!(validate_relative_path(Path::new("C:escape.pdf")).is_err());
        assert!(validate_relative_path(Path::new("./C:/escape.pdf")).is_err());
        assert!(validate_relative_path(Path::new("./C:escape.pdf")).is_err());
        assert_eq!(
            validate_relative_path(Path::new("./figures/fig1.pdf")).unwrap(),
            PathBuf::from("figures").join("fig1.pdf")
        );
    }

    #[test]
    fn rejects_reserved_metrics_filename_collisions() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join(SYNC_TOML),
            r#"
schema_version = 1
[output]
target = "latex"
[metrics]
latex_file = "MANIFEST.json"
"#,
        )
        .unwrap();
        assert!(matches!(
            load_sync_config(dir.path()),
            Err(PaperlinkError::DestinationCollision { .. })
        ));

        fs::write(
            dir.path().join(SYNC_TOML),
            r#"
schema_version = 1
[output]
target = "both"
[metrics]
latex_file = "shared.out"
typst_file = "shared.out"
"#,
        )
        .unwrap();
        assert!(matches!(
            load_sync_config(dir.path()),
            Err(PaperlinkError::DestinationCollision { .. })
        ));
    }

    #[test]
    fn rejects_nonexistent_parent_dotdot_landing_inside_code_dir() {
        let dir = TempDir::new().unwrap();
        let code = dir.path().join("code");
        fs::create_dir_all(&code).unwrap();
        let canonical_code = fs::canonicalize(&code).unwrap();
        let tricky = code.join("nonexistent").join("..").join("nested-paper");
        assert!(matches!(
            ensure_outside_code_dir(&canonical_code, &tricky),
            Err(PaperlinkError::PathTraversal { .. })
        ));
    }

    #[test]
    fn rejects_unsupported_schema_version() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join(SYNC_TOML), "schema_version = 99\n").unwrap();
        assert!(matches!(
            load_sync_config(dir.path()),
            Err(PaperlinkError::UnsupportedSchemaVersion {
                found: 99,
                expected: 1
            })
        ));
    }

    #[test]
    fn resolves_code_dir_precedence_without_env_mutation() {
        let dir = TempDir::new().unwrap();
        let paper = dir.path().join("paper");
        let code_local = dir.path().join("code_local");
        let code_env = dir.path().join("code_env");
        let code_cli = dir.path().join("code_cli");
        fs::create_dir_all(&paper).unwrap();
        fs::create_dir_all(&code_local).unwrap();
        fs::create_dir_all(&code_env).unwrap();
        fs::create_dir_all(&code_cli).unwrap();

        write_local_config(&paper, "../code_local").unwrap();

        let from_local = resolve_code_dir(&paper, None, None).unwrap();
        assert_eq!(from_local, fs::canonicalize(&code_local).unwrap());

        let env_str = code_env.to_string_lossy().into_owned();
        let from_env = resolve_code_dir(&paper, None, Some(&env_str)).unwrap();
        assert_eq!(from_env, fs::canonicalize(&code_env).unwrap());

        let from_cli = resolve_code_dir(&paper, Some(&code_cli), Some(&env_str)).unwrap();
        assert_eq!(from_cli, fs::canonicalize(&code_cli).unwrap());
    }

    #[test]
    fn computes_sibling_relative_path_with_slashes() {
        let dir = TempDir::new().unwrap();
        let root = strip_verbatim_prefix(&fs::canonicalize(dir.path()).unwrap());
        let paper = root.join("study-paper");
        let code = root.join("study");
        assert_eq!(compute_relative_or_absolute(&paper, &code), "../study");
    }

    #[test]
    fn find_paper_root_and_code_dir_respect_explicit_cwd() {
        let dir = TempDir::new().unwrap();
        let paper = dir.path().join("sub").join("paper");
        let code = dir.path().join("code");
        fs::create_dir_all(&paper).unwrap();
        fs::create_dir_all(&code).unwrap();
        fs::write(paper.join(SYNC_TOML), "schema_version = 1\n").unwrap();

        let found = find_paper_root(Some(Path::new("sub/paper")), dir.path()).unwrap();
        assert_eq!(
            found,
            strip_verbatim_prefix(&fs::canonicalize(&paper).unwrap())
        );

        let resolved_code =
            resolve_code_dir_from(&paper, dir.path(), Some(Path::new("code")), None).unwrap();
        assert_eq!(resolved_code, fs::canonicalize(&code).unwrap());
    }

    #[test]
    fn validates_single_dir_name_including_drive_prefix() {
        assert!(is_valid_single_dir_name("my-study-paper"));
        assert!(!is_valid_single_dir_name(""));
        assert!(!is_valid_single_dir_name("."));
        assert!(!is_valid_single_dir_name(".."));
        assert!(!is_valid_single_dir_name("a/b"));
        assert!(!is_valid_single_dir_name(r"a\b"));
        assert!(!is_valid_single_dir_name("C:escape"));
    }
}
