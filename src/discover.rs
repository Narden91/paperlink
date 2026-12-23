//! Read-only codebase artifact discovery and assisted `sync.toml` rule updates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use walkdir::{DirEntry, WalkDir};

use crate::config::{
    MANIFEST_FILENAME, SYNC_TOML, SyncConfig, path_to_slash_string, validate_dest_within,
    validate_relative_path, validate_source_within,
};
use crate::error::{PaperlinkError, Result};
use crate::glob_resolve::is_glob_pattern;
use crate::hash::atomic_write_bytes;
use crate::manifest::ArtifactCategory;

/// Safety cap on discovered files so scanning huge data directories stays fast.
pub const MAX_DISCOVERED_FILES: usize = 2_000;

const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    "venv",
    "__pycache__",
    "dist",
    "mlruns",
    "wandb",
    "site-packages",
    "htmlcov",
];

const SKIP_FILENAMES: &[&str] = &[
    "cargo.toml",
    "cargo.lock",
    "pyproject.toml",
    "ruff.toml",
    "pixi.toml",
    "rustfmt.toml",
    "clippy.toml",
    "package.json",
    "package-lock.json",
    "tsconfig.json",
    "jsconfig.json",
    "pyrightconfig.json",
    "composer.json",
    "biome.json",
    "renovate.json",
    "vercel.json",
    "sync.toml",
    ".paperlink.local.toml",
    "manifest.json",
];

const OUTPUT_DIR_NAMES: &[&str] = &[
    "outputs",
    "output",
    "results",
    "result",
    "figures",
    "figure",
    "figs",
    "fig",
    "plots",
    "plot",
    "tables",
    "table",
    "metrics",
    "artifacts",
    "paper_assets",
    "manuscript_assets",
    "exports",
    "export",
    "generated",
];

/// One candidate file inside `code_dir` discovered for `sync.toml` selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateArtifact {
    /// Normalized path relative to `code_dir` using `/` separators.
    pub source_rel: String,
    /// Assigned artifact category (`Figures`, `Tables`, `Files`, or `Metrics`).
    pub category: ArtifactCategory,
    /// Relative destination under `<output.dir>/<category>/` (unused for `Metrics`).
    pub dest: String,
    /// Whether this item is selected for inclusion in `sync.toml`.
    pub selected: bool,
    /// File size in bytes when present on disk.
    pub bytes: u64,
    /// `true` when located under a common output/results directory.
    pub in_output_dir: bool,
}

/// Result of scanning `code_dir` and merging existing rules from `sync.toml`.
#[derive(Debug, Clone)]
pub struct DiscoveryResult {
    /// Discovered and pre-selected candidates, sorted with output directories first.
    pub items: Vec<CandidateArtifact>,
    /// Existing glob rules in `sync.toml` preserved untouched on save.
    pub preserved_globs: Vec<(ArtifactCategory, String, String)>,
    /// Existing `[[metrics.csv_tables]]` sources preserved untouched on save.
    pub preserved_csv_tables: Vec<String>,
    /// `true` when the scan reached [`MAX_DISCOVERED_FILES`].
    pub truncated: bool,
}

/// Scan `canonical_code_dir` read-only and merge with the current `sync.toml` configuration.
///
/// Existing exact-file entries in `cfg` start selected with their configured category and
/// destination. Glob rules and `[[metrics.csv_tables]]` are listed separately and preserved.
pub fn discover_codebase_candidates(
    canonical_code_dir: &Path,
    cfg: &SyncConfig,
    include_all: bool,
) -> Result<DiscoveryResult> {
    let mut existing_exact: BTreeMap<String, (ArtifactCategory, String)> = BTreeMap::new();
    let mut preserved_globs: Vec<(ArtifactCategory, String, String)> = Vec::new();

    collect_existing_rules(
        ArtifactCategory::Figures,
        &cfg.figures,
        &mut existing_exact,
        &mut preserved_globs,
    );
    collect_existing_rules(
        ArtifactCategory::Tables,
        &cfg.tables,
        &mut existing_exact,
        &mut preserved_globs,
    );
    collect_existing_rules(
        ArtifactCategory::Files,
        &cfg.files,
        &mut existing_exact,
        &mut preserved_globs,
    );

    for src in &cfg.metrics.sources {
        let norm = normalize_existing_source(src);
        existing_exact
            .entry(norm)
            .or_insert_with(|| (ArtifactCategory::Metrics, String::new()));
    }

    let preserved_csv_tables: Vec<String> = cfg
        .metrics
        .csv_tables
        .iter()
        .map(|r| r.source.clone())
        .collect();

    let mut discovered_by_src: BTreeMap<String, CandidateArtifact> = BTreeMap::new();
    let mut truncated = false;

    let walker = WalkDir::new(canonical_code_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(should_descend);

    for entry_res in walker {
        let Ok(entry) = entry_res else {
            continue;
        };
        let ft = entry.file_type();
        if !ft.is_file() && !ft.is_symlink() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(canonical_code_dir) else {
            continue;
        };
        let Ok(clean_rel) = validate_relative_path(rel) else {
            continue;
        };
        let source_rel = path_to_slash_string(&clean_rel);
        if source_rel.is_empty() {
            continue;
        }

        let Ok(canonical_src) = validate_source_within(canonical_code_dir, entry.path()) else {
            continue;
        };
        if !canonical_src.is_file() {
            continue;
        }

        let already_selected = existing_exact.get(&source_rel);
        let category = if let Some((cat, _)) = already_selected {
            *cat
        } else if let Some(auto_cat) = classify_candidate(&clean_rel, &canonical_src, include_all) {
            auto_cat
        } else {
            continue;
        };

        if discovered_by_src.len() >= MAX_DISCOVERED_FILES && already_selected.is_none() {
            truncated = true;
            continue;
        }

        let dest = match already_selected {
            Some((_, configured_dest)) => configured_dest.clone(),
            None if category == ArtifactCategory::Metrics => String::new(),
            None => default_dest_for_source(&source_rel),
        };
        let bytes = fs::metadata(&canonical_src).map_or(0, |m| m.len());
        let in_output_dir = is_in_output_dir(&source_rel);

        discovered_by_src.insert(
            source_rel.clone(),
            CandidateArtifact {
                source_rel,
                category,
                dest,
                selected: already_selected.is_some(),
                bytes,
                in_output_dir,
            },
        );
    }

    // Always retain existing exact-file rules from sync.toml even if skipped or missing on disk.
    for (source_rel, (category, dest)) in existing_exact {
        discovered_by_src
            .entry(source_rel.clone())
            .or_insert_with(|| {
                let in_output_dir = is_in_output_dir(&source_rel);
                CandidateArtifact {
                    source_rel,
                    category,
                    dest,
                    selected: true,
                    bytes: 0,
                    in_output_dir,
                }
            });
    }

    let mut items: Vec<CandidateArtifact> = discovered_by_src.into_values().collect();
    disambiguate_default_dests(&mut items);

    items.sort_by(|a, b| {
        b.in_output_dir
            .cmp(&a.in_output_dir)
            .then_with(|| a.source_rel.cmp(&b.source_rel))
    });

    Ok(DiscoveryResult {
        items,
        preserved_globs,
        preserved_csv_tables,
        truncated,
    })
}

/// Return a default relative destination filename for `source_rel`.
#[must_use]
pub fn default_dest_for_source(source_rel: &str) -> String {
    Path::new(source_rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| source_rel.to_owned())
}

/// Apply user selection onto a cloned [`SyncConfig`], preserving `[output]`, glob rules,
/// `[[metrics.csv_tables]]`, and `[metrics.format.*]`, and validating paths and collisions.
pub fn apply_selection_to_config(
    base: &SyncConfig,
    items: &[CandidateArtifact],
) -> Result<SyncConfig> {
    let mut updated = base.clone();

    // Preserve glob rules in each map; exact-file rules are rebuilt from `items`.
    updated.figures.retain(|src, _| is_glob_pattern(src));
    updated.tables.retain(|src, _| is_glob_pattern(src));
    updated.files.retain(|src, _| is_glob_pattern(src));
    updated.metrics.sources.clear();

    let mut reserved_ci: BTreeMap<String, String> = BTreeMap::new();
    reserved_ci.insert(
        MANIFEST_FILENAME.to_ascii_lowercase(),
        MANIFEST_FILENAME.to_owned(),
    );
    if updated.output.target.includes_latex() {
        reserved_ci.insert(
            updated.metrics.latex_file.to_ascii_lowercase(),
            format!("metrics ({})", updated.metrics.latex_file),
        );
    }
    if updated.output.target.includes_typst() {
        reserved_ci.insert(
            updated.metrics.typst_file.to_ascii_lowercase(),
            format!("metrics ({})", updated.metrics.typst_file),
        );
    }

    let mut seen_dest_ci: BTreeMap<String, String> = BTreeMap::new();
    let mut metric_sources: BTreeSet<String> = BTreeSet::new();

    for item in items.iter().filter(|it| it.selected) {
        let clean_src = validate_relative_path(Path::new(&item.source_rel))?;
        if clean_src.as_os_str().is_empty() {
            return Err(PaperlinkError::MissingSource {
                path: PathBuf::from(&item.source_rel),
            });
        }
        let src_slash = path_to_slash_string(&clean_src);

        if item.category == ArtifactCategory::Metrics {
            metric_sources.insert(src_slash);
            continue;
        }

        let raw_dest = item.dest.trim();
        let chosen_dest = if raw_dest.is_empty() {
            default_dest_for_source(&src_slash)
        } else {
            raw_dest.to_owned()
        };
        let clean_dest = validate_relative_path(Path::new(&chosen_dest))?;
        if clean_dest.as_os_str().is_empty() {
            return Err(PaperlinkError::PathTraversal {
                path: PathBuf::from(&chosen_dest),
                reason: "destination file path must not be empty".to_owned(),
            });
        }
        let dest_slash = path_to_slash_string(&clean_dest);
        let full_output_dest = full_dest_under_output(item.category, &dest_slash);
        let full_dest_ci = full_output_dest.to_ascii_lowercase();

        if let Some(owner) = reserved_ci.get(&full_dest_ci) {
            return Err(PaperlinkError::DestinationCollision {
                dest: PathBuf::from(&full_output_dest),
                first: PathBuf::from(owner),
                second: PathBuf::from(&src_slash),
            });
        }
        if let Some(existing_src) = seen_dest_ci.get(&full_dest_ci) {
            return Err(PaperlinkError::DestinationCollision {
                dest: PathBuf::from(&full_output_dest),
                first: PathBuf::from(existing_src),
                second: PathBuf::from(&src_slash),
            });
        }
        seen_dest_ci.insert(full_dest_ci, src_slash.clone());

        match item.category {
            ArtifactCategory::Figures => {
                updated.figures.insert(src_slash, dest_slash);
            }
            ArtifactCategory::Tables => {
                updated.tables.insert(src_slash, dest_slash);
            }
            ArtifactCategory::Files => {
                updated.files.insert(src_slash, dest_slash);
            }
            ArtifactCategory::Metrics => {}
        }
    }

    updated.metrics.sources = metric_sources.into_iter().collect();
    Ok(updated)
}

/// Serialize `cfg` deterministically with `\n` endings and write `<paper_dir>/sync.toml` atomically.
pub fn save_sync_config(
    paper_dir: &Path,
    canonical_code_dir: &Path,
    cfg: &SyncConfig,
) -> Result<PathBuf> {
    let canonical_paper =
        fs::canonicalize(paper_dir).map_err(|e| PaperlinkError::io(paper_dir, e))?;
    validate_dest_within(&canonical_paper, canonical_code_dir, Path::new(SYNC_TOML))?;

    let path = paper_dir.join(SYNC_TOML);
    let mut rendered = toml::to_string_pretty(cfg).map_err(|e| PaperlinkError::ConfigParse {
        path: path.clone(),
        message: e.to_string(),
    })?;
    if rendered.contains('\r') {
        rendered = rendered.replace("\r\n", "\n");
    }
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }

    atomic_write_bytes(&path, rendered.as_bytes())?;
    Ok(path)
}

fn collect_existing_rules(
    category: ArtifactCategory,
    rules: &BTreeMap<String, String>,
    existing_exact: &mut BTreeMap<String, (ArtifactCategory, String)>,
    preserved_globs: &mut Vec<(ArtifactCategory, String, String)>,
) {
    for (src, dest) in rules {
        if is_glob_pattern(src) {
            preserved_globs.push((category, src.clone(), dest.clone()));
        } else {
            let norm = normalize_existing_source(src);
            existing_exact.insert(norm, (category, dest.clone()));
        }
    }
}

fn normalize_existing_source(src: &str) -> String {
    match validate_relative_path(Path::new(src)) {
        Ok(clean) if !clean.as_os_str().is_empty() => path_to_slash_string(&clean),
        _ => src.replace('\\', "/"),
    }
}

fn should_descend(entry: &DirEntry) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    if !entry.file_type().is_dir() {
        return true;
    }
    let name = entry.file_name().to_string_lossy();
    if name.starts_with('.') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !SKIP_DIRS.contains(&lower.as_str()) && !lower.ends_with(".egg-info")
}

fn classify_candidate(
    rel_path: &Path,
    canonical_abs: &Path,
    include_all: bool,
) -> Option<ArtifactCategory> {
    let file_name = rel_path.file_name()?.to_string_lossy();
    let lower_name = file_name.to_ascii_lowercase();

    if !include_all && (file_name.starts_with('.') || SKIP_FILENAMES.contains(&lower_name.as_str()))
    {
        return None;
    }

    let ext = rel_path
        .extension()
        .or_else(|| canonical_abs.extension())
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    match ext.as_str() {
        "pdf" | "png" | "svg" | "eps" | "jpg" | "jpeg" | "tif" | "tiff" => {
            Some(ArtifactCategory::Figures)
        }
        "tex" | "typ" => Some(ArtifactCategory::Tables),
        "json" | "toml" => Some(ArtifactCategory::Metrics),
        "csv" => {
            if looks_like_kv_csv(canonical_abs) {
                Some(ArtifactCategory::Metrics)
            } else {
                Some(ArtifactCategory::Files)
            }
        }
        "tsv" | "bib" | "parquet" | "npz" | "npy" | "rds" | "rdata" => {
            Some(ArtifactCategory::Files)
        }
        _ if include_all => Some(ArtifactCategory::Files),
        _ => None,
    }
}

/// Quickly sample the first few KiB of a CSV file to distinguish 2-column `key,value`
/// metrics files from wide data tables.
fn looks_like_kv_csv(path: &Path) -> bool {
    const SAMPLE_BYTES: usize = 4096;
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut buf = vec![0u8; SAMPLE_BYTES];
    let Ok(n) = file.read(&mut buf) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    buf.truncate(n);
    // Drop a potentially partial final line when the file is larger than the sample window.
    if n == SAMPLE_BYTES {
        if let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') {
            buf.truncate(last_nl + 1);
        }
    }

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(buf.as_slice());

    let mut sampled_rows = 0usize;
    for rec_res in reader.records().take(4) {
        let Ok(rec) = rec_res else {
            return false;
        };
        if rec.len() != 2 {
            return false;
        }
        sampled_rows += 1;
    }
    sampled_rows > 0
}

fn is_in_output_dir(source_rel: &str) -> bool {
    source_rel.split('/').any(|seg| {
        let lower = seg.to_ascii_lowercase();
        OUTPUT_DIR_NAMES.contains(&lower.as_str())
    })
}

fn full_dest_under_output(category: ArtifactCategory, dest_slash: &str) -> String {
    let subdir = category.dest_subdir();
    if subdir.is_empty() {
        dest_slash.to_owned()
    } else {
        format!("{subdir}/{dest_slash}")
    }
}

/// When two unselected candidates share the same default destination under `<output.dir>`,
/// disambiguate them using their relative source path so selecting both never collides.
fn disambiguate_default_dests(items: &mut [CandidateArtifact]) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in items.iter() {
        if item.category == ArtifactCategory::Metrics {
            continue;
        }
        let key = full_dest_under_output(item.category, &item.dest).to_ascii_lowercase();
        *counts.entry(key).or_insert(0) += 1;
    }

    for item in items.iter_mut() {
        if item.category == ArtifactCategory::Metrics || item.selected {
            continue;
        }
        let key = full_dest_under_output(item.category, &item.dest).to_ascii_lowercase();
        if counts.get(&key).copied().unwrap_or(0) > 1 {
            item.dest.clone_from(&item.source_rel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CsvTableRule, MetricFormatRule, MetricsConfig, OutputConfig};
    use tempfile::TempDir;

    fn base_config() -> SyncConfig {
        SyncConfig {
            schema_version: 1,
            output: OutputConfig::default(),
            figures: BTreeMap::new(),
            tables: BTreeMap::new(),
            files: BTreeMap::new(),
            metrics: MetricsConfig::default(),
        }
    }

    #[test]
    fn discovers_candidates_skips_noise_and_preselects_existing_rules() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("code");
        fs::create_dir_all(code.join("outputs/run1")).unwrap();
        fs::create_dir_all(code.join("outputs/run2")).unwrap();
        fs::create_dir_all(code.join("target/debug")).unwrap();
        fs::create_dir_all(code.join(".git")).unwrap();

        fs::write(code.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        fs::write(code.join("target/debug/junk.pdf"), b"%PDF").unwrap();
        fs::write(code.join(".git/hidden.json"), b"{}").unwrap();
        fs::write(code.join("outputs/roc.pdf"), b"%PDF-roc").unwrap();
        fs::write(code.join("outputs/run1/plot.pdf"), b"%PDF-1").unwrap();
        fs::write(code.join("outputs/run2/plot.pdf"), b"%PDF-2").unwrap();
        fs::write(
            code.join("outputs/tab.tex"),
            "\\begin{tabular}{l}\\end{tabular}",
        )
        .unwrap();
        fs::write(code.join("outputs/metrics.json"), r#"{"auroc": 0.9}"#).unwrap();
        fs::write(code.join("outputs/kv.csv"), "key,value\np,0.01\n").unwrap();
        fs::write(code.join("outputs/wide.csv"), "cohort,auc,n\na,0.8,100\n").unwrap();
        fs::write(code.join("notes.xyz"), b"extra").unwrap();

        let canonical_code = fs::canonicalize(&code).unwrap();
        let mut cfg = base_config();
        cfg.figures
            .insert("outputs/roc.pdf".to_owned(), "fig_roc.pdf".to_owned());
        cfg.figures
            .insert("outputs/ablation/*.pdf".to_owned(), "ablation/".to_owned());
        cfg.metrics.sources.push("outputs/metrics.json".to_owned());

        let found = discover_codebase_candidates(&canonical_code, &cfg, false).unwrap();
        assert!(!found.truncated);
        assert_eq!(found.preserved_globs.len(), 1);

        let by_src: BTreeMap<&str, &CandidateArtifact> = found
            .items
            .iter()
            .map(|i| (i.source_rel.as_str(), i))
            .collect();

        assert!(!by_src.contains_key("Cargo.toml"));
        assert!(!by_src.contains_key("target/debug/junk.pdf"));
        assert!(!by_src.contains_key(".git/hidden.json"));
        assert!(!by_src.contains_key("notes.xyz"));

        assert!(by_src["outputs/roc.pdf"].selected);
        assert_eq!(by_src["outputs/roc.pdf"].dest, "fig_roc.pdf");
        assert!(by_src["outputs/metrics.json"].selected);
        assert_eq!(
            by_src["outputs/metrics.json"].category,
            ArtifactCategory::Metrics
        );
        assert_eq!(by_src["outputs/kv.csv"].category, ArtifactCategory::Metrics);
        assert_eq!(by_src["outputs/wide.csv"].category, ArtifactCategory::Files);
        assert_eq!(by_src["outputs/tab.tex"].category, ArtifactCategory::Tables);

        // Colliding basenames (`plot.pdf`) must be disambiguated automatically.
        assert_eq!(
            by_src["outputs/run1/plot.pdf"].dest,
            "outputs/run1/plot.pdf"
        );
        assert_eq!(
            by_src["outputs/run2/plot.pdf"].dest,
            "outputs/run2/plot.pdf"
        );

        // `include_all = true` discovers arbitrary extensions too.
        let found_all = discover_codebase_candidates(&canonical_code, &cfg, true).unwrap();
        assert!(found_all.items.iter().any(|i| i.source_rel == "notes.xyz"));
    }

    #[test]
    fn apply_and_save_preserves_globs_csv_tables_and_format_rules() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("code");
        let paper = root.path().join("paper");
        fs::create_dir_all(&code).unwrap();
        fs::create_dir_all(&paper).unwrap();
        let canonical_code = fs::canonicalize(&code).unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("outputs/ablation/*.pdf".to_owned(), "ablation/".to_owned());
        cfg.figures
            .insert("outputs/old.pdf".to_owned(), "old.pdf".to_owned());
        cfg.metrics.csv_tables.push(CsvTableRule {
            source: "outputs/cohorts.csv".to_owned(),
            id_column: "cohort".to_owned(),
            prefix: Some("cohort".to_owned()),
        });
        cfg.metrics.format.insert(
            "auroc".to_owned(),
            MetricFormatRule {
                decimals: Some(3),
                ..Default::default()
            },
        );

        let items = vec![
            CandidateArtifact {
                source_rel: "outputs/new_fig.pdf".to_owned(),
                category: ArtifactCategory::Figures,
                dest: "fig_new.pdf".to_owned(),
                selected: true,
                bytes: 10,
                in_output_dir: true,
            },
            CandidateArtifact {
                source_rel: "outputs/old.pdf".to_owned(),
                category: ArtifactCategory::Figures,
                dest: "old.pdf".to_owned(),
                selected: false,
                bytes: 10,
                in_output_dir: true,
            },
            CandidateArtifact {
                source_rel: "outputs/metrics.json".to_owned(),
                category: ArtifactCategory::Metrics,
                dest: String::new(),
                selected: true,
                bytes: 10,
                in_output_dir: true,
            },
        ];

        let updated = apply_selection_to_config(&cfg, &items).unwrap();
        assert!(updated.figures.contains_key("outputs/ablation/*.pdf"));
        assert!(updated.figures.contains_key("outputs/new_fig.pdf"));
        assert!(!updated.figures.contains_key("outputs/old.pdf"));
        assert_eq!(updated.metrics.sources, vec!["outputs/metrics.json"]);
        assert_eq!(updated.metrics.csv_tables.len(), 1);
        assert_eq!(updated.metrics.format["auroc"].decimals, Some(3));

        let saved_path = save_sync_config(&paper, &canonical_code, &updated).unwrap();
        assert!(saved_path.is_file());
        let raw = fs::read_to_string(&saved_path).unwrap();
        assert!(!raw.contains('\r'));
        let reloaded = crate::config::load_sync_config(&paper).unwrap();
        assert_eq!(reloaded, updated);
    }

    #[test]
    fn apply_rejects_duplicate_case_insensitive_destinations() {
        let cfg = base_config();
        let items = vec![
            CandidateArtifact {
                source_rel: "outputs/a.pdf".to_owned(),
                category: ArtifactCategory::Figures,
                dest: "Fig.pdf".to_owned(),
                selected: true,
                bytes: 1,
                in_output_dir: true,
            },
            CandidateArtifact {
                source_rel: "outputs/b.pdf".to_owned(),
                category: ArtifactCategory::Figures,
                dest: "fig.pdf".to_owned(),
                selected: true,
                bytes: 1,
                in_output_dir: true,
            },
        ];
        assert!(matches!(
            apply_selection_to_config(&cfg, &items),
            Err(PaperlinkError::DestinationCollision { .. })
        ));
    }
}
