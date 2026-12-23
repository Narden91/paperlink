//! Glob expansion, path boundary validation, and destination collision detection.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use globset::GlobBuilder;
use walkdir::WalkDir;

use crate::config::{
    MANIFEST_FILENAME, SyncConfig, is_drive_prefix_segment, path_to_slash_string,
    validate_relative_path, validate_source_within,
};
use crate::error::{PaperlinkError, Result};
use crate::manifest::ArtifactCategory;

/// One resolved copy rule mapping a validated source file inside `code_dir`
/// to a unique destination inside `<paper_dir>/<output.dir>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedArtifact {
    /// Category (`figures`, `tables`, or `files`).
    pub category: ArtifactCategory,
    /// Normalized source path relative to `code_dir`, using `/` separators.
    pub source_rel: String,
    /// Canonical absolute source path inside `code_dir`.
    pub source_abs: PathBuf,
    /// Destination path relative to `output.dir`.
    pub dest_rel: PathBuf,
    /// Normalized destination path relative to `output.dir`, using `/` separators.
    pub dest_slash: String,
}

/// Returns `true` if `pattern` uses glob metacharacters (`*`, `?`, `[`, or `{`).
#[must_use]
pub fn is_glob_pattern(pattern: &str) -> bool {
    pattern.contains(['*', '?', '[', '{'])
}

/// Expand all `[figures]`, `[tables]`, and `[files]` rules in `cfg`, validating
/// path boundaries and rejecting empty globs and duplicate destinations.
pub fn resolve_all_artifacts(
    canonical_code_dir: &Path,
    cfg: &SyncConfig,
) -> Result<Vec<ResolvedArtifact>> {
    let mut by_dest: BTreeMap<String, ResolvedArtifact> = BTreeMap::new();
    let mut seen_ci: BTreeMap<String, String> = BTreeMap::new();
    let reserved = reserved_destinations(cfg);

    let sections: [(ArtifactCategory, &BTreeMap<String, String>); 3] = [
        (ArtifactCategory::Figures, &cfg.figures),
        (ArtifactCategory::Tables, &cfg.tables),
        (ArtifactCategory::Files, &cfg.files),
    ];

    for (category, rules) in sections {
        for (src_pattern, dest_spec) in rules {
            if is_glob_pattern(src_pattern) {
                resolve_glob_rule(
                    canonical_code_dir,
                    category,
                    src_pattern,
                    dest_spec,
                    &reserved,
                    &mut by_dest,
                    &mut seen_ci,
                )?;
            } else {
                resolve_exact_rule(
                    canonical_code_dir,
                    category,
                    src_pattern,
                    dest_spec,
                    &reserved,
                    &mut by_dest,
                    &mut seen_ci,
                )?;
            }
        }
    }

    Ok(by_dest.into_values().collect())
}

/// Collect unique existing parent directories inside `code_dir` that should be
/// watched by `paperlink watch`.
#[must_use]
pub fn collect_watch_roots(canonical_code_dir: &Path, cfg: &SyncConfig) -> Vec<PathBuf> {
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();

    let all_patterns = cfg
        .figures
        .keys()
        .chain(cfg.tables.keys())
        .chain(cfg.files.keys())
        .chain(cfg.metrics.sources.iter())
        .chain(cfg.metrics.csv_tables.iter().map(|r| &r.source));

    for pattern in all_patterns {
        let candidate = if is_glob_pattern(pattern) {
            if validate_glob_pattern_safety(pattern).is_err() {
                continue;
            }
            let norm = normalize_pattern(pattern);
            let prefix = longest_non_glob_prefix(&norm);
            if prefix.is_empty() {
                canonical_code_dir.to_path_buf()
            } else {
                canonical_code_dir.join(prefix)
            }
        } else {
            let Ok(rel) = validate_relative_path(Path::new(pattern)) else {
                continue;
            };
            if rel.as_os_str().is_empty() {
                canonical_code_dir.to_path_buf()
            } else {
                let p = canonical_code_dir.join(rel);
                p.parent()
                    .map_or_else(|| canonical_code_dir.to_path_buf(), Path::to_path_buf)
            }
        };

        // Walk upward until an existing directory canonicalizing inside `canonical_code_dir` is found.
        let mut probe = candidate;
        while !probe.is_dir() {
            if !probe.pop() || !probe.starts_with(canonical_code_dir) {
                probe = canonical_code_dir.to_path_buf();
                break;
            }
        }
        if let Ok(canonical_probe) = fs::canonicalize(&probe) {
            if canonical_probe.starts_with(canonical_code_dir) {
                dirs.insert(canonical_probe);
            }
        }
    }

    if dirs.is_empty() {
        dirs.insert(canonical_code_dir.to_path_buf());
    }

    dirs.into_iter().collect()
}

fn reserved_destinations(cfg: &SyncConfig) -> BTreeMap<String, String> {
    let mut reserved = BTreeMap::new();
    reserved.insert(
        MANIFEST_FILENAME.to_ascii_lowercase(),
        MANIFEST_FILENAME.to_owned(),
    );
    if cfg.output.target.includes_latex() {
        reserved.insert(
            cfg.metrics.latex_file.to_ascii_lowercase(),
            format!("metrics ({})", cfg.metrics.latex_file),
        );
    }
    if cfg.output.target.includes_typst() {
        reserved.insert(
            cfg.metrics.typst_file.to_ascii_lowercase(),
            format!("metrics ({})", cfg.metrics.typst_file),
        );
    }
    reserved
}

#[allow(clippy::too_many_arguments)]
fn resolve_exact_rule(
    canonical_code_dir: &Path,
    category: ArtifactCategory,
    src_str: &str,
    dest_str: &str,
    reserved: &BTreeMap<String, String>,
    by_dest: &mut BTreeMap<String, ResolvedArtifact>,
    seen_ci: &mut BTreeMap<String, String>,
) -> Result<()> {
    let src_rel_path = validate_relative_path(Path::new(src_str))?;
    if src_rel_path.as_os_str().is_empty() {
        return Err(PaperlinkError::MissingSource {
            path: PathBuf::from(src_str),
        });
    }

    let candidate = canonical_code_dir.join(&src_rel_path);
    let canonical_src = validate_source_within(canonical_code_dir, &candidate)?;
    if !canonical_src.is_file() {
        return Err(PaperlinkError::MissingSource { path: candidate });
    }

    let dest_rel_part = validate_relative_path(Path::new(dest_str))?;
    if dest_rel_part.as_os_str().is_empty() {
        return Err(PaperlinkError::PathTraversal {
            path: PathBuf::from(dest_str),
            reason: "destination file path must not be empty".to_owned(),
        });
    }

    let dest_rel = prefix_category_dest(category, &dest_rel_part);
    let dest_slash = path_to_slash_string(&dest_rel);
    let source_rel = path_to_slash_string(&src_rel_path);

    insert_artifact(
        reserved,
        by_dest,
        seen_ci,
        ResolvedArtifact {
            category,
            source_rel,
            source_abs: canonical_src,
            dest_rel,
            dest_slash,
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_glob_rule(
    canonical_code_dir: &Path,
    category: ArtifactCategory,
    src_pattern: &str,
    dest_spec: &str,
    reserved: &BTreeMap<String, String>,
    by_dest: &mut BTreeMap<String, ResolvedArtifact>,
    seen_ci: &mut BTreeMap<String, String>,
) -> Result<()> {
    validate_glob_pattern_safety(src_pattern)?;

    if !is_glob_dir_destination(dest_spec) {
        return Err(PaperlinkError::InvalidGlobDestination {
            pattern: src_pattern.to_owned(),
            dest: dest_spec.to_owned(),
        });
    }

    let dest_dir_rel = if dest_spec.is_empty() || dest_spec == "." {
        PathBuf::new()
    } else {
        validate_relative_path(Path::new(dest_spec))?
    };

    let normalized = normalize_pattern(src_pattern);
    let glob = GlobBuilder::new(&normalized)
        .literal_separator(true)
        .build()
        .map_err(|e| PaperlinkError::InvalidGlob {
            pattern: src_pattern.to_owned(),
            message: e.to_string(),
        })?;
    let matcher = glob.compile_matcher();

    let non_glob_prefix = longest_non_glob_prefix(&normalized);
    let walk_root = if non_glob_prefix.is_empty() {
        canonical_code_dir.to_path_buf()
    } else {
        canonical_code_dir.join(&non_glob_prefix)
    };

    if !walk_root.exists() {
        return Err(PaperlinkError::EmptyGlob {
            pattern: src_pattern.to_owned(),
        });
    }
    // Confirm the walk root itself does not escape via symlink.
    let _ = validate_source_within(canonical_code_dir, &walk_root)?;

    let mut hits: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for entry_res in WalkDir::new(&walk_root).follow_links(false) {
        let entry = entry_res?;

        let ft = entry.file_type();
        if !ft.is_file() && !ft.is_symlink() {
            continue;
        }

        let Ok(rel_from_code) = entry.path().strip_prefix(canonical_code_dir) else {
            continue;
        };
        let rel_slash = path_to_slash_string(rel_from_code);
        if !matcher.is_match(&rel_slash) {
            continue;
        }

        let canonical_src = validate_source_within(canonical_code_dir, entry.path())?;
        if !canonical_src.is_file() {
            continue;
        }

        let tail = if non_glob_prefix.is_empty() {
            rel_from_code.to_path_buf()
        } else {
            rel_from_code
                .strip_prefix(&non_glob_prefix)
                .unwrap_or(rel_from_code)
                .to_path_buf()
        };
        let clean_tail = validate_relative_path(&tail)?;
        hits.push((rel_slash, canonical_src, clean_tail));
    }

    if hits.is_empty() {
        return Err(PaperlinkError::EmptyGlob {
            pattern: src_pattern.to_owned(),
        });
    }

    hits.sort_by(|a, b| a.0.cmp(&b.0));

    for (source_rel, source_abs, tail) in hits {
        let mut combined = dest_dir_rel.clone();
        combined.push(&tail);
        let dest_rel = prefix_category_dest(category, &combined);
        let dest_slash = path_to_slash_string(&dest_rel);

        insert_artifact(
            reserved,
            by_dest,
            seen_ci,
            ResolvedArtifact {
                category,
                source_rel,
                source_abs,
                dest_rel,
                dest_slash,
            },
        )?;
    }

    Ok(())
}

fn insert_artifact(
    reserved: &BTreeMap<String, String>,
    by_dest: &mut BTreeMap<String, ResolvedArtifact>,
    seen_ci: &mut BTreeMap<String, String>,
    artifact: ResolvedArtifact,
) -> Result<()> {
    let dest_key_ci = artifact.dest_slash.to_ascii_lowercase();
    if let Some(owner) = reserved.get(&dest_key_ci) {
        return Err(PaperlinkError::DestinationCollision {
            dest: PathBuf::from(&artifact.dest_slash),
            first: PathBuf::from(owner),
            second: PathBuf::from(&artifact.source_rel),
        });
    }
    if let Some(existing_source) = seen_ci.get(&dest_key_ci) {
        return Err(PaperlinkError::DestinationCollision {
            dest: PathBuf::from(&artifact.dest_slash),
            first: PathBuf::from(existing_source),
            second: PathBuf::from(&artifact.source_rel),
        });
    }
    seen_ci.insert(dest_key_ci, artifact.source_rel.clone());
    by_dest.insert(artifact.dest_slash.clone(), artifact);
    Ok(())
}

fn prefix_category_dest(category: ArtifactCategory, rel: &Path) -> PathBuf {
    let subdir = category.dest_subdir();
    if subdir.is_empty() {
        rel.to_path_buf()
    } else {
        Path::new(subdir).join(rel)
    }
}

fn is_glob_dir_destination(dest: &str) -> bool {
    dest.is_empty() || dest == "." || dest.ends_with('/')
}

fn validate_glob_pattern_safety(pattern: &str) -> Result<()> {
    if pattern.starts_with('/') || pattern.starts_with('\\') {
        return Err(PaperlinkError::PathTraversal {
            path: PathBuf::from(pattern),
            reason: "glob pattern must be relative to code_dir".to_owned(),
        });
    }
    for segment in pattern.split(['/', '\\']) {
        if segment == ".." {
            return Err(PaperlinkError::PathTraversal {
                path: PathBuf::from(pattern),
                reason: "parent directory (`..`) is not allowed in glob patterns".to_owned(),
            });
        }
        if is_drive_prefix_segment(segment) {
            return Err(PaperlinkError::PathTraversal {
                path: PathBuf::from(pattern),
                reason: "drive-prefixed glob pattern is not allowed".to_owned(),
            });
        }
    }
    Ok(())
}

fn normalize_pattern(pattern: &str) -> String {
    pattern
        .replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn longest_non_glob_prefix(normalized_pattern: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in normalized_pattern.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if is_glob_pattern(seg) {
            break;
        }
        parts.push(seg);
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use tempfile::TempDir;

    use super::*;
    use crate::config::{MetricsConfig, OutputConfig};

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
    fn expands_recursive_glob_preserving_nested_subdirs() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(dir.path().join("outputs/exp/run1")).unwrap();
        fs::create_dir_all(dir.path().join("outputs/exp/run2")).unwrap();
        fs::write(dir.path().join("outputs/exp/run1/plot.pdf"), b"1").unwrap();
        fs::write(dir.path().join("outputs/exp/run2/plot.pdf"), b"2").unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("outputs/exp/**/*.pdf".to_owned(), "exp/".to_owned());

        let resolved = resolve_all_artifacts(&canonical, &cfg).unwrap();
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].dest_slash, "figures/exp/run1/plot.pdf");
        assert_eq!(resolved[1].dest_slash, "figures/exp/run2/plot.pdf");
    }

    #[test]
    fn rejects_empty_glob_and_non_dir_glob_dest() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("outputs/*.pdf".to_owned(), "single.pdf".to_owned());
        assert!(matches!(
            resolve_all_artifacts(&canonical, &cfg),
            Err(PaperlinkError::InvalidGlobDestination { .. })
        ));

        let mut cfg2 = base_config();
        cfg2.figures
            .insert("outputs/*.pdf".to_owned(), "figs/".to_owned());
        assert!(matches!(
            resolve_all_artifacts(&canonical, &cfg2),
            Err(PaperlinkError::EmptyGlob { .. })
        ));
    }

    #[test]
    fn detects_destination_collisions_between_rules_and_metrics() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        fs::write(dir.path().join("a.pdf"), b"a").unwrap();
        fs::write(dir.path().join("b.pdf"), b"b").unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("a.pdf".to_owned(), "same.pdf".to_owned());
        cfg.figures
            .insert("b.pdf".to_owned(), "same.pdf".to_owned());
        assert!(matches!(
            resolve_all_artifacts(&canonical, &cfg),
            Err(PaperlinkError::DestinationCollision { .. })
        ));

        let mut cfg2 = base_config();
        cfg2.files
            .insert("a.pdf".to_owned(), "results.tex".to_owned());
        assert!(matches!(
            resolve_all_artifacts(&canonical, &cfg2),
            Err(PaperlinkError::DestinationCollision { .. })
        ));
    }

    #[test]
    fn rejects_parent_traversal_in_glob_pattern() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("../secret/*.pdf".to_owned(), "out/".to_owned());
        assert!(matches!(
            resolve_all_artifacts(&canonical, &cfg),
            Err(PaperlinkError::PathTraversal { .. })
        ));
    }

    #[test]
    fn rejects_case_insensitive_collisions_and_normalizes_dot_segments() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(dir.path().join("outputs")).unwrap();
        fs::write(dir.path().join("outputs/a.pdf"), b"a").unwrap();
        fs::write(dir.path().join("outputs/b.pdf"), b"b").unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("outputs/a.pdf".to_owned(), "Fig.pdf".to_owned());
        cfg.figures
            .insert("outputs/b.pdf".to_owned(), "fig.pdf".to_owned());
        assert!(matches!(
            resolve_all_artifacts(&canonical, &cfg),
            Err(PaperlinkError::DestinationCollision { .. })
        ));

        let mut cfg_dot = base_config();
        cfg_dot
            .figures
            .insert("outputs/./*.pdf".to_owned(), "figs/".to_owned());
        let resolved = resolve_all_artifacts(&canonical, &cfg_dot).unwrap();
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].dest_slash, "figures/figs/a.pdf");
    }

    #[test]
    fn collect_watch_roots_ignores_traversal_patterns() {
        let dir = TempDir::new().unwrap();
        let code = dir.path().join("code");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&code).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let canonical_code = fs::canonicalize(&code).unwrap();

        let mut cfg = base_config();
        cfg.figures
            .insert("../outside/secret.pdf".to_owned(), "secret.pdf".to_owned());
        cfg.figures
            .insert("../outside/*.pdf".to_owned(), "out/".to_owned());

        let roots = collect_watch_roots(&canonical_code, &cfg);
        assert_eq!(roots, vec![canonical_code]);
    }
}
