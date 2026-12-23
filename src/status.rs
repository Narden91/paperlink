//! `paperlink status`: drift detection across `code_dir`, `sync.toml`, and `generated/MANIFEST.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::PAPERLINK_VERSION;
use crate::cli::StatusArgs;
use crate::config::{
    MANIFEST_FILENAME, SyncConfig, find_paper_root, load_sync_config, path_to_slash_string,
    resolve_code_dir_from, strip_verbatim_prefix, validate_dest_within, validate_relative_path,
    validate_source_within,
};
use crate::error::{PaperlinkError, Result};
use crate::git::{GitMetadata, inspect_git};
use crate::glob_resolve::{is_glob_pattern, resolve_all_artifacts};
use crate::hash::sha256_file;
use crate::manifest::{ArtifactCategory, ArtifactEntry, load_manifest};
use crate::metrics::load_metrics;
use crate::render::render_configured_metrics;

/// Drift classification for a single declared or recorded artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DriftState {
    /// Source, manifest, and generated file all match.
    UpToDate,
    /// Source file or rendered metrics changed since last sync.
    SourceModified,
    /// File inside `generated/` was edited manually after last sync.
    GeneratedModified,
    /// Rule is declared in `sync.toml` but not yet recorded in `MANIFEST.json`.
    NewInConfig,
    /// Entry exists in `MANIFEST.json` but is no longer declared in `sync.toml`.
    RemovedFromConfig,
    /// Declared source file or glob match does not exist in `code_dir`.
    MissingSource,
    /// Recorded artifact is missing from `generated/`.
    MissingGenerated,
}

impl DriftState {
    /// Uppercase display label matching the CLI specification.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UpToDate => "UP_TO_DATE",
            Self::SourceModified => "SOURCE_MODIFIED",
            Self::GeneratedModified => "GENERATED_MODIFIED",
            Self::NewInConfig => "NEW_IN_CONFIG",
            Self::RemovedFromConfig => "REMOVED_FROM_CONFIG",
            Self::MissingSource => "MISSING_SOURCE",
            Self::MissingGenerated => "MISSING_GENERATED",
        }
    }

    /// Returns `true` when this state represents drift.
    #[must_use]
    pub const fn is_drift(self) -> bool {
        !matches!(self, Self::UpToDate)
    }
}

/// One row in the `paperlink status` report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusItem {
    /// Drift classification.
    pub state: DriftState,
    /// Artifact category.
    pub category: ArtifactCategory,
    /// Source path or pattern relative to `code_dir`.
    pub source: String,
    /// Destination path relative to `output.dir`.
    pub dest: String,
}

/// Git comparison between `MANIFEST.json` and the current `code_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitDrift {
    /// Git state recorded in `MANIFEST.json`.
    pub manifest: Option<GitMetadata>,
    /// Current Git state of `code_dir`.
    pub current: Option<GitMetadata>,
    /// `true` if commit, dirty status, or Git repository presence changed.
    pub drifted: bool,
}

/// Full report returned by [`compute_status`].
#[derive(Debug, Clone, Serialize)]
pub struct StatusReport {
    /// Manuscript root path.
    pub paper_dir: String,
    /// Resolved `code_dir` path.
    pub code_dir: String,
    /// Whether `MANIFEST.json` exists.
    pub manifest_present: bool,
    /// Git comparison details.
    pub git: GitDrift,
    /// Whether any drift was detected (git, manifest absence, or any item != `UP_TO_DATE`).
    pub has_drift: bool,
    /// Sorted list of artifact drift classifications.
    pub items: Vec<StatusItem>,
}

/// Compute the full drift report without enforcing `--check` exit codes.
pub fn compute_status(
    args: &StatusArgs,
    cwd: &Path,
    env_code_dir: Option<&str>,
) -> Result<StatusReport> {
    let paper_dir = find_paper_root(args.paper.as_deref(), cwd)?;
    let canonical_paper =
        fs::canonicalize(&paper_dir).map_err(|e| PaperlinkError::io(&paper_dir, e))?;
    let cfg = load_sync_config(&paper_dir)?;
    let canonical_code =
        resolve_code_dir_from(&paper_dir, cwd, args.code.as_deref(), env_code_dir)?;

    validate_dest_within(&canonical_paper, &canonical_code, &cfg.output.dir)?;

    let output_dir = paper_dir.join(&cfg.output.dir);
    let canonical_output = if output_dir.exists() {
        let canonical =
            fs::canonicalize(&output_dir).map_err(|e| PaperlinkError::io(&output_dir, e))?;
        if !canonical.starts_with(&canonical_paper) || canonical.starts_with(&canonical_code) {
            return Err(PaperlinkError::PathTraversal {
                path: output_dir,
                reason: "output directory escaped paper_dir or entered code_dir".to_owned(),
            });
        }
        validate_dest_within(&canonical, &canonical_code, Path::new(MANIFEST_FILENAME))?;
        Some(canonical)
    } else {
        None
    };

    let manifest = load_manifest(&output_dir)?;
    let current_git = inspect_git(&canonical_code)?;

    let manifest_git = manifest.as_ref().and_then(|m| m.git.clone());
    let git_drifted = match (&manifest_git, &current_git) {
        (None, None) => false,
        (Some(old), Some(cur)) => old.commit != cur.commit || old.dirty != cur.dirty,
        _ => true,
    };

    let manifest_by_dest: BTreeMap<String, &ArtifactEntry> = manifest
        .as_ref()
        .map(|m| m.artifacts.iter().map(|a| (a.dest.clone(), a)).collect())
        .unwrap_or_default();

    let mut items: Vec<StatusItem> = Vec::new();
    let mut seen_dests: BTreeSet<String> = BTreeSet::new();

    collect_file_artifact_status(
        &canonical_code,
        &output_dir,
        canonical_output.as_deref(),
        &cfg,
        &manifest_by_dest,
        &mut seen_dests,
        &mut items,
    )?;

    collect_metrics_status(
        &canonical_code,
        &output_dir,
        canonical_output.as_deref(),
        &cfg,
        current_git.as_ref(),
        &manifest_by_dest,
        &mut seen_dests,
        &mut items,
    )?;

    for (dest, entry) in &manifest_by_dest {
        if !seen_dests.contains(dest) {
            items.push(StatusItem {
                state: DriftState::RemovedFromConfig,
                category: entry.category,
                source: entry.source.clone(),
                dest: dest.clone(),
            });
        }
    }

    items.sort_by(|a, b| a.dest.cmp(&b.dest).then_with(|| a.source.cmp(&b.source)));

    let has_drift =
        manifest.is_none() || git_drifted || items.iter().any(|item| item.state.is_drift());

    Ok(StatusReport {
        paper_dir: path_to_slash_string(&paper_dir),
        code_dir: path_to_slash_string(&strip_verbatim_prefix(&canonical_code)),
        manifest_present: manifest.is_some(),
        git: GitDrift {
            manifest: manifest_git,
            current: current_git,
            drifted: git_drifted,
        },
        has_drift,
        items,
    })
}

/// Convert a drifted [`StatusReport`] into `Err(PaperlinkError::DriftDetected)` when `--check` is set.
pub fn enforce_status_check(report: &StatusReport) -> Result<()> {
    if !report.has_drift {
        return Ok(());
    }
    let drifted_count = report.items.iter().filter(|i| i.state.is_drift()).count();
    let mut parts: Vec<String> = Vec::new();
    if !report.manifest_present {
        parts.push("MANIFEST.json missing".to_owned());
    }
    if report.git.drifted {
        parts.push("git state changed".to_owned());
    }
    if drifted_count > 0 {
        parts.push(format!("{drifted_count} artifact(s) out of sync"));
    }
    Err(PaperlinkError::DriftDetected {
        summary: parts.join(", "),
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_file_artifact_status(
    canonical_code: &Path,
    output_dir: &Path,
    canonical_output: Option<&Path>,
    cfg: &SyncConfig,
    manifest_by_dest: &BTreeMap<String, &ArtifactEntry>,
    seen_dests: &mut BTreeSet<String>,
    items: &mut Vec<StatusItem>,
) -> Result<()> {
    // Fast path: when all rules resolve cleanly, reuse the exact glob/collision resolver.
    match resolve_all_artifacts(canonical_code, cfg) {
        Ok(resolved) => {
            for art in resolved {
                if let Some(canon_out) = canonical_output {
                    validate_dest_within(canon_out, canonical_code, &art.dest_rel)?;
                }
                let (src_sha, _) = sha256_file(&art.source_abs)?;
                let dest_abs = output_dir.join(&art.dest_rel);
                let state = classify_item(
                    &src_sha,
                    manifest_by_dest.get(&art.dest_slash).copied(),
                    &dest_abs,
                )?;
                seen_dests.insert(art.dest_slash.clone());
                items.push(StatusItem {
                    state,
                    category: art.category,
                    source: art.source_rel,
                    dest: art.dest_slash,
                });
            }
            return Ok(());
        }
        Err(PaperlinkError::MissingSource { .. } | PaperlinkError::EmptyGlob { .. }) => {
            // Fall through to per-rule inspection so missing sources are reported as MISSING_SOURCE.
        }
        Err(other) => return Err(other),
    }

    let sections: [(ArtifactCategory, &BTreeMap<String, String>); 3] = [
        (ArtifactCategory::Figures, &cfg.figures),
        (ArtifactCategory::Tables, &cfg.tables),
        (ArtifactCategory::Files, &cfg.files),
    ];

    let mut seen_dest_sources: BTreeMap<String, String> = BTreeMap::new();
    for (category, rules) in sections {
        for (src_pattern, dest_spec) in rules {
            let mut single_cfg = SyncConfig {
                schema_version: cfg.schema_version,
                output: cfg.output.clone(),
                figures: BTreeMap::new(),
                tables: BTreeMap::new(),
                files: BTreeMap::new(),
                metrics: cfg.metrics.clone(),
            };
            match category {
                ArtifactCategory::Figures => {
                    single_cfg
                        .figures
                        .insert(src_pattern.clone(), dest_spec.clone());
                }
                ArtifactCategory::Tables => {
                    single_cfg
                        .tables
                        .insert(src_pattern.clone(), dest_spec.clone());
                }
                ArtifactCategory::Files => {
                    single_cfg
                        .files
                        .insert(src_pattern.clone(), dest_spec.clone());
                }
                ArtifactCategory::Metrics => {}
            }

            match resolve_all_artifacts(canonical_code, &single_cfg) {
                Ok(resolved) => {
                    for art in resolved {
                        let dest_ci = art.dest_slash.to_ascii_lowercase();
                        if let Some(first_src) = seen_dest_sources.get(&dest_ci) {
                            return Err(PaperlinkError::DestinationCollision {
                                dest: PathBuf::from(&art.dest_slash),
                                first: PathBuf::from(first_src),
                                second: PathBuf::from(&art.source_rel),
                            });
                        }
                        seen_dest_sources.insert(dest_ci, art.source_rel.clone());
                        if let Some(canon_out) = canonical_output {
                            validate_dest_within(canon_out, canonical_code, &art.dest_rel)?;
                        }
                        let (src_sha, _) = sha256_file(&art.source_abs)?;
                        let dest_abs = output_dir.join(&art.dest_rel);
                        let state = classify_item(
                            &src_sha,
                            manifest_by_dest.get(&art.dest_slash).copied(),
                            &dest_abs,
                        )?;
                        seen_dests.insert(art.dest_slash.clone());
                        items.push(StatusItem {
                            state,
                            category: art.category,
                            source: art.source_rel,
                            dest: art.dest_slash,
                        });
                    }
                }
                Err(PaperlinkError::MissingSource { .. } | PaperlinkError::EmptyGlob { .. }) => {
                    let dest_slash = approximate_dest_slash(category, src_pattern, dest_spec)?;
                    seen_dests.insert(dest_slash.clone());
                    items.push(StatusItem {
                        state: DriftState::MissingSource,
                        category,
                        source: src_pattern.clone(),
                        dest: dest_slash,
                    });
                }
                Err(other) => return Err(other),
            }
        }
    }

    Ok(())
}

fn approximate_dest_slash(
    category: ArtifactCategory,
    src_pattern: &str,
    dest_spec: &str,
) -> Result<String> {
    if !is_glob_pattern(src_pattern) {
        let _ = validate_relative_path(Path::new(src_pattern))?;
    }
    let clean_dest = if dest_spec.is_empty() || dest_spec == "." {
        PathBuf::new()
    } else {
        validate_relative_path(Path::new(dest_spec))?
    };
    let subdir = category.dest_subdir();
    let full = if subdir.is_empty() {
        clean_dest
    } else {
        Path::new(subdir).join(clean_dest)
    };
    Ok(path_to_slash_string(&full))
}

#[allow(clippy::too_many_arguments)]
fn collect_metrics_status(
    canonical_code: &Path,
    output_dir: &Path,
    canonical_output: Option<&Path>,
    cfg: &SyncConfig,
    current_git: Option<&GitMetadata>,
    manifest_by_dest: &BTreeMap<String, &ArtifactEntry>,
    seen_dests: &mut BTreeSet<String>,
    items: &mut Vec<StatusItem>,
) -> Result<()> {
    // Check whether any metric source is missing while still validating path safety.
    let mut missing_sources: Vec<String> = Vec::new();
    for src in cfg
        .metrics
        .sources
        .iter()
        .chain(cfg.metrics.csv_tables.iter().map(|r| &r.source))
    {
        let rel = validate_relative_path(Path::new(src))?;
        let candidate = canonical_code.join(&rel);
        match validate_source_within(canonical_code, &candidate) {
            Ok(canonical_src) if canonical_src.is_file() => {}
            Ok(_) | Err(PaperlinkError::MissingSource { .. }) => {
                missing_sources.push(path_to_slash_string(&rel));
            }
            Err(other) => return Err(other),
        }
    }

    if !missing_sources.is_empty() {
        let joined = missing_sources.join(",");
        if cfg.output.target.includes_latex() {
            seen_dests.insert(cfg.metrics.latex_file.clone());
            items.push(StatusItem {
                state: DriftState::MissingSource,
                category: ArtifactCategory::Metrics,
                source: joined.clone(),
                dest: cfg.metrics.latex_file.clone(),
            });
        }
        if cfg.output.target.includes_typst() {
            seen_dests.insert(cfg.metrics.typst_file.clone());
            items.push(StatusItem {
                state: DriftState::MissingSource,
                category: ArtifactCategory::Metrics,
                source: joined,
                dest: cfg.metrics.typst_file.clone(),
            });
        }
        return Ok(());
    }

    let loaded = load_metrics(canonical_code, &cfg.metrics)?;
    let source_label: String = loaded
        .sources
        .iter()
        .map(|s| s.source.as_str())
        .collect::<Vec<_>>()
        .join(",");

    for rendered in render_configured_metrics(cfg, &loaded.entries, PAPERLINK_VERSION, current_git)
    {
        if let Some(canon_out) = canonical_output {
            validate_dest_within(canon_out, canonical_code, Path::new(&rendered.dest_slash))?;
        }
        let dest_abs = output_dir.join(&rendered.dest_slash);
        let state = classify_item(
            &rendered.sha256,
            manifest_by_dest.get(&rendered.dest_slash).copied(),
            &dest_abs,
        )?;
        seen_dests.insert(rendered.dest_slash.clone());
        items.push(StatusItem {
            state,
            category: ArtifactCategory::Metrics,
            source: source_label.clone(),
            dest: rendered.dest_slash,
        });
    }

    Ok(())
}

fn classify_item(
    expected_sha: &str,
    recorded: Option<&ArtifactEntry>,
    dest_abs: &Path,
) -> Result<DriftState> {
    let Some(entry) = recorded else {
        return Ok(DriftState::NewInConfig);
    };
    if !dest_abs.is_file() {
        return Ok(DriftState::MissingGenerated);
    }
    if expected_sha != entry.sha256 {
        return Ok(DriftState::SourceModified);
    }
    let (actual_gen_sha, _) = sha256_file(dest_abs)?;
    if actual_gen_sha != entry.sha256 {
        return Ok(DriftState::GeneratedModified);
    }
    Ok(DriftState::UpToDate)
}
