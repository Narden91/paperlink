//! `paperlink sync` execution: artifact hashing, incremental atomic writes,
//! pruning, metrics rendering, and `MANIFEST.json` generation.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

use crate::cli::SyncArgs;
use crate::config::{
    MANIFEST_FILENAME, SUPPORTED_SCHEMA_VERSION, SyncConfig, find_paper_root, load_sync_config,
    path_to_slash_string, resolve_code_dir_from, strip_verbatim_prefix, validate_dest_within,
};
use crate::error::{PaperlinkError, Result};
use crate::git::{GitMetadata, inspect_git, require_strict_git};
use crate::glob_resolve::{ResolvedArtifact, resolve_all_artifacts};
use crate::hash::{atomic_copy_and_hash, atomic_write_bytes, sha256_file};
use crate::manifest::{ArtifactCategory, ArtifactEntry, Manifest, load_manifest, save_manifest};
use crate::metrics::{LoadedMetrics, load_metrics};
use crate::render::render_configured_metrics;
use crate::time_util::now_utc_rfc3339;

/// Crate version recorded in generated headers and `MANIFEST.json`.
pub use crate::PAPERLINK_VERSION;

/// Action planned or performed for a single path inside `<paper_dir>/<output.dir>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SyncActionKind {
    /// Destination file did not exist and was created.
    Create,
    /// Destination file existed with a different SHA-256 and was replaced.
    Update,
    /// Destination file already matched the source SHA-256 and was left untouched.
    Unchanged,
    /// Stale file inside `output.dir` was removed.
    Prune,
}

impl SyncActionKind {
    /// Uppercase action label used in CLI output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "CREATE",
            Self::Update => "UPDATE",
            Self::Unchanged => "UNCHANGED",
            Self::Prune => "PRUNE",
        }
    }
}

/// One item in the `paperlink sync` summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyncActionItem {
    /// Action kind (`CREATE`, `UPDATE`, `UNCHANGED`, or `PRUNE`).
    pub action: SyncActionKind,
    /// Artifact category (`None` for pruned stale files).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<ArtifactCategory>,
    /// Source path relative to `code_dir` (empty for pruned items).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Destination path relative to `output.dir`, using `/` separators.
    pub dest: String,
    /// SHA-256 digest of the target content (omitted for pruned items).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Content size in bytes (omitted for pruned items).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// Machine- and human-readable summary produced by [`run_sync`].
#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    /// Manuscript directory.
    pub paper_dir: String,
    /// Resolved `code_dir`.
    pub code_dir: String,
    /// Output directory relative to `paper_dir`.
    pub output_dir: String,
    /// Whether `--dry-run` prevented disk writes.
    pub dry_run: bool,
    /// Git state inspected from `code_dir`.
    pub git: Option<GitMetadata>,
    /// Whether `MANIFEST.json` was written (false on dry-run or unchanged idempotent sync).
    pub manifest_updated: bool,
    /// Sorted list of artifact and prune actions.
    pub actions: Vec<SyncActionItem>,
}

struct PlannedWrite {
    entry: ArtifactEntry,
    action: SyncActionKind,
    dest_abs: PathBuf,
    payload: WritePayload,
}

enum WritePayload {
    CopyFrom(PathBuf),
    Bytes(Vec<u8>),
}

/// Execute `paperlink sync` with explicit `cwd` and `env_code_dir` (no global env reads).
pub fn run_sync(args: &SyncArgs, cwd: &Path, env_code_dir: Option<&str>) -> Result<SyncReport> {
    let paper_dir = find_paper_root(args.paper.as_deref(), cwd)?;
    let canonical_paper =
        fs::canonicalize(&paper_dir).map_err(|e| PaperlinkError::io(&paper_dir, e))?;
    let cfg = load_sync_config(&paper_dir)?;
    let canonical_code =
        resolve_code_dir_from(&paper_dir, cwd, args.code.as_deref(), env_code_dir)?;

    // Reject output directories that escape paper_dir or land inside code_dir (e.g. via symlink/junction).
    validate_dest_within(&canonical_paper, &canonical_code, &cfg.output.dir)?;

    let git = inspect_git(&canonical_code)?;
    if args.strict {
        require_strict_git(&canonical_code, git.as_ref())?;
    }

    let resolved_artifacts = resolve_all_artifacts(&canonical_code, &cfg)?;
    let loaded_metrics = load_metrics(&canonical_code, &cfg.metrics)?;

    let output_dir = paper_dir.join(&cfg.output.dir);
    let existing_canonical_output = if output_dir.exists() {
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

    let (mut planned, expected_dests) = plan_sync_writes(
        &output_dir,
        existing_canonical_output.as_deref(),
        &canonical_code,
        &cfg,
        git.as_ref(),
        resolved_artifacts,
        &loaded_metrics,
    )?;

    let prune_enabled = cfg.output.prune && !args.no_prune;
    let prune_targets = if prune_enabled && output_dir.is_dir() {
        let targets = collect_prune_targets(&output_dir, &expected_dests)?;
        if let Some(ref canonical_output) = existing_canonical_output {
            for (rel_slash, _) in &targets {
                validate_dest_within(canonical_output, &canonical_code, Path::new(rel_slash))?;
            }
        }
        targets
    } else {
        Vec::new()
    };

    let mut manifest_updated = false;
    if !args.dry_run {
        manifest_updated = apply_sync_writes(
            &canonical_paper,
            &canonical_code,
            &output_dir,
            git.as_ref(),
            loaded_metrics.sources,
            &mut planned,
            &prune_targets,
        )?;
    }

    let mut actions: Vec<SyncActionItem> = planned
        .into_iter()
        .map(|p| SyncActionItem {
            action: p.action,
            category: Some(p.entry.category),
            source: Some(p.entry.source),
            dest: p.entry.dest,
            sha256: Some(p.entry.sha256),
            bytes: Some(p.entry.bytes),
        })
        .collect();

    for (rel_slash, _) in prune_targets {
        actions.push(SyncActionItem {
            action: SyncActionKind::Prune,
            category: None,
            source: None,
            dest: rel_slash,
            sha256: None,
            bytes: None,
        });
    }

    Ok(SyncReport {
        paper_dir: path_to_slash_string(&paper_dir),
        code_dir: path_to_slash_string(&strip_verbatim_prefix(&canonical_code)),
        output_dir: path_to_slash_string(&cfg.output.dir),
        dry_run: args.dry_run,
        git,
        manifest_updated,
        actions,
    })
}

fn plan_sync_writes(
    output_dir: &Path,
    existing_canonical_output: Option<&Path>,
    canonical_code: &Path,
    cfg: &SyncConfig,
    git: Option<&GitMetadata>,
    resolved_artifacts: Vec<ResolvedArtifact>,
    loaded_metrics: &LoadedMetrics,
) -> Result<(Vec<PlannedWrite>, BTreeSet<String>)> {
    let mut planned: Vec<PlannedWrite> = Vec::new();
    let mut expected_dests: BTreeSet<String> = BTreeSet::new();

    for art in resolved_artifacts {
        if let Some(canonical_output) = existing_canonical_output {
            validate_dest_within(canonical_output, canonical_code, &art.dest_rel)?;
        }
        let (src_sha, src_bytes) = sha256_file(&art.source_abs)?;
        let dest_abs = output_dir.join(&art.dest_rel);
        let action = classify_write(&dest_abs, &src_sha)?;

        expected_dests.insert(art.dest_slash.clone());
        planned.push(PlannedWrite {
            entry: ArtifactEntry {
                category: art.category,
                source: art.source_rel,
                dest: art.dest_slash,
                sha256: src_sha,
                bytes: src_bytes,
            },
            action,
            dest_abs,
            payload: WritePayload::CopyFrom(art.source_abs),
        });
    }

    let metrics_source_label: String = loaded_metrics
        .sources
        .iter()
        .map(|s| s.source.as_str())
        .collect::<Vec<_>>()
        .join(",");

    for rendered in render_configured_metrics(cfg, &loaded_metrics.entries, PAPERLINK_VERSION, git)
    {
        if let Some(canonical_output) = existing_canonical_output {
            validate_dest_within(
                canonical_output,
                canonical_code,
                Path::new(&rendered.dest_slash),
            )?;
        }
        let len = rendered.bytes.len() as u64;
        let dest_abs = output_dir.join(&rendered.dest_slash);
        let action = classify_write(&dest_abs, &rendered.sha256)?;

        expected_dests.insert(rendered.dest_slash.clone());
        planned.push(PlannedWrite {
            entry: ArtifactEntry {
                category: ArtifactCategory::Metrics,
                source: metrics_source_label.clone(),
                dest: rendered.dest_slash,
                sha256: rendered.sha256,
                bytes: len,
            },
            action,
            dest_abs,
            payload: WritePayload::Bytes(rendered.bytes),
        });
    }

    planned.sort_by(|a, b| a.entry.dest.cmp(&b.entry.dest));
    Ok((planned, expected_dests))
}

fn apply_sync_writes(
    canonical_paper: &Path,
    canonical_code: &Path,
    output_dir: &Path,
    git: Option<&GitMetadata>,
    metrics_sources: Vec<crate::manifest::MetricsSourceDigest>,
    planned: &mut [PlannedWrite],
    prune_targets: &[(String, PathBuf)],
) -> Result<bool> {
    fs::create_dir_all(output_dir).map_err(|e| PaperlinkError::io(output_dir, e))?;
    let canonical_output =
        fs::canonicalize(output_dir).map_err(|e| PaperlinkError::io(output_dir, e))?;
    if !canonical_output.starts_with(canonical_paper)
        || canonical_output.starts_with(canonical_code)
    {
        return Err(PaperlinkError::PathTraversal {
            path: output_dir.to_path_buf(),
            reason: "output directory escaped paper_dir or entered code_dir".to_owned(),
        });
    }

    // Validate every destination, prune target, and manifest path before modifying disk.
    for item in planned.iter() {
        validate_dest_within(
            &canonical_output,
            canonical_code,
            Path::new(&item.entry.dest),
        )?;
    }
    for (rel_slash, _) in prune_targets {
        validate_dest_within(&canonical_output, canonical_code, Path::new(rel_slash))?;
    }
    validate_dest_within(
        &canonical_output,
        canonical_code,
        Path::new(MANIFEST_FILENAME),
    )?;

    // Read existing manifest before mutating disk so corrupt or newer-schema manifests fail cleanly.
    let existing_manifest = load_manifest(output_dir)?;

    for item in planned.iter_mut() {
        if matches!(item.action, SyncActionKind::Create | SyncActionKind::Update) {
            match &item.payload {
                WritePayload::CopyFrom(src) => {
                    // Hash the exact bytes written so MANIFEST.json never drifts if `src` changes mid-sync.
                    let (written_sha, written_bytes) = atomic_copy_and_hash(src, &item.dest_abs)?;
                    item.entry.sha256 = written_sha;
                    item.entry.bytes = written_bytes;
                }
                WritePayload::Bytes(bytes) => {
                    atomic_write_bytes(&item.dest_abs, bytes)?;
                }
            }
        }
    }

    for (_, abs_path) in prune_targets {
        if abs_path.exists() {
            fs::remove_file(abs_path).map_err(|e| PaperlinkError::io(abs_path, e))?;
        }
    }

    if !prune_targets.is_empty() {
        remove_empty_subdirs(output_dir, &canonical_output)?;
    }

    let mut new_manifest = Manifest {
        schema_version: SUPPORTED_SCHEMA_VERSION,
        paperlink_version: PAPERLINK_VERSION.to_owned(),
        synced_at: now_utc_rfc3339(),
        git: git.cloned(),
        metrics_sources,
        artifacts: planned.iter().map(|p| p.entry.clone()).collect(),
    };
    new_manifest.sort_deterministic();

    let need_write_manifest = match existing_manifest {
        Some(ref old) => !old.same_content(&new_manifest) || !prune_targets.is_empty(),
        None => true,
    };
    if need_write_manifest {
        let _ = save_manifest(output_dir, &mut new_manifest)?;
        return Ok(true);
    }
    Ok(false)
}

fn classify_write(dest_abs: &Path, expected_sha: &str) -> Result<SyncActionKind> {
    if !dest_abs.exists() {
        return Ok(SyncActionKind::Create);
    }
    if dest_abs.is_file() {
        let (existing_sha, _) = sha256_file(dest_abs)?;
        if existing_sha == expected_sha {
            return Ok(SyncActionKind::Unchanged);
        }
    }
    Ok(SyncActionKind::Update)
}

fn collect_prune_targets(
    output_dir: &Path,
    expected_dests: &BTreeSet<String>,
) -> Result<Vec<(String, PathBuf)>> {
    let mut stale: Vec<(String, PathBuf)> = Vec::new();
    for entry_res in WalkDir::new(output_dir).follow_links(false) {
        let entry = entry_res?;
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(output_dir) else {
            continue;
        };
        let rel_slash = path_to_slash_string(rel);
        if rel_slash == MANIFEST_FILENAME || expected_dests.contains(&rel_slash) {
            continue;
        }
        stale.push((rel_slash, entry.into_path()));
    }
    stale.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(stale)
}

fn remove_empty_subdirs(output_dir: &Path, canonical_output: &Path) -> Result<()> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for entry_res in WalkDir::new(output_dir).follow_links(false) {
        let entry = entry_res?;
        if entry.file_type().is_dir() && entry.path() != output_dir {
            dirs.push(entry.into_path());
        }
    }

    // Remove deepest directories first so newly emptied parents can also be removed.
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for dir in dirs {
        let Ok(canon) = fs::canonicalize(&dir) else {
            continue;
        };
        if !canon.starts_with(canonical_output) || canon == canonical_output {
            continue;
        }
        let is_empty = fs::read_dir(&dir)
            .map_err(|e| PaperlinkError::io(&dir, e))?
            .next()
            .is_none();
        if is_empty {
            fs::remove_dir(&dir).map_err(|e| PaperlinkError::io(&dir, e))?;
        }
    }
    Ok(())
}
