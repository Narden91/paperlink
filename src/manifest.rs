//! `MANIFEST.json` schema, deterministic sorting, and atomic load/save.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::SUPPORTED_SCHEMA_VERSION;
use crate::error::{PaperlinkError, Result};
use crate::git::GitMetadata;
use crate::hash::atomic_write_bytes;

/// Filename of the generated manifest inside `<paper_dir>/<output.dir>`.
pub const MANIFEST_FILENAME: &str = "MANIFEST.json";

/// Artifact category recorded in `MANIFEST.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactCategory {
    /// Figure assets mapped from `[figures]`.
    Figures,
    /// Table assets mapped from `[tables]`.
    Tables,
    /// Arbitrary extra files mapped from `[files]`.
    Files,
    /// Generated metrics macro files (`results.tex`, `results.typ`).
    Metrics,
}

impl ArtifactCategory {
    /// Lowercase category name used in manifests and output summaries.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Figures => "figures",
            Self::Tables => "tables",
            Self::Files => "files",
            Self::Metrics => "metrics",
        }
    }

    /// Destination subdirectory under `output.dir` for file-copy categories.
    #[must_use]
    pub const fn dest_subdir(self) -> &'static str {
        match self {
            Self::Figures => "figures",
            Self::Tables => "tables",
            Self::Files | Self::Metrics => "",
        }
    }
}

/// Digest of a single metric source file inside `code_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsSourceDigest {
    /// Source path relative to `code_dir`, using `/` separators.
    pub source: String,
    /// Lowercase hex SHA-256 of the source file.
    pub sha256: String,
}

/// Provenance entry for one file written inside `<paper_dir>/<output.dir>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactEntry {
    /// Artifact category (`figures`, `tables`, `files`, or `metrics`).
    pub category: ArtifactCategory,
    /// Source path(s) relative to `code_dir`, using `/` separators.
    pub source: String,
    /// Destination path relative to `output.dir`, using `/` separators.
    pub dest: String,
    /// Lowercase hex SHA-256 of the written file.
    pub sha256: String,
    /// File size in bytes.
    pub bytes: u64,
}

/// Complete provenance manifest saved to `<output.dir>/MANIFEST.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Schema version (must be `1`).
    pub schema_version: u32,
    /// Version of `paperlink` that generated this manifest.
    pub paperlink_version: String,
    /// UTC RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
    pub synced_at: String,
    /// Git state of `code_dir`, or `None` if `code_dir` is not a Git repository.
    pub git: Option<GitMetadata>,
    /// Sorted digests of all metric input files.
    pub metrics_sources: Vec<MetricsSourceDigest>,
    /// Sorted list of all artifacts produced inside `output.dir`.
    pub artifacts: Vec<ArtifactEntry>,
}

impl Manifest {
    /// Sort `metrics_sources` by `source` ascending and `artifacts` by `dest` ascending.
    pub fn sort_deterministic(&mut self) {
        self.metrics_sources.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then_with(|| a.sha256.cmp(&b.sha256))
        });
        self.artifacts
            .sort_by(|a, b| a.dest.cmp(&b.dest).then_with(|| a.source.cmp(&b.source)));
    }

    /// Compare two manifests for semantic equality, ignoring `synced_at`.
    #[must_use]
    pub fn same_content(&self, other: &Self) -> bool {
        self.schema_version == other.schema_version
            && self.paperlink_version == other.paperlink_version
            && self.git == other.git
            && self.metrics_sources == other.metrics_sources
            && self.artifacts == other.artifacts
    }

    /// Serialize to deterministic pretty JSON with `\n` line endings and a trailing newline.
    pub fn to_pretty_json(&self) -> Result<String> {
        let mut s = serde_json::to_string_pretty(self).map_err(|e| PaperlinkError::Json {
            message: e.to_string(),
        })?;
        if s.contains('\r') {
            s = s.replace("\r\n", "\n");
        }
        if !s.ends_with('\n') {
            s.push('\n');
        }
        Ok(s)
    }
}

/// Return the path to `MANIFEST.json` inside `output_dir`.
#[must_use]
pub fn manifest_path(output_dir: &Path) -> PathBuf {
    output_dir.join(MANIFEST_FILENAME)
}

/// Load `<output_dir>/MANIFEST.json` if it exists.
pub fn load_manifest(output_dir: &Path) -> Result<Option<Manifest>> {
    let path = manifest_path(output_dir);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| PaperlinkError::io(&path, e))?;
    let manifest: Manifest = serde_json::from_str(&raw).map_err(|e| PaperlinkError::Json {
        message: format!("{}: {e}", path.display()),
    })?;

    if manifest.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(PaperlinkError::UnsupportedSchemaVersion {
            found: manifest.schema_version,
            expected: SUPPORTED_SCHEMA_VERSION,
        });
    }

    Ok(Some(manifest))
}

/// Save `manifest` atomically to `<output_dir>/MANIFEST.json` after deterministic sorting.
pub fn save_manifest(output_dir: &Path, manifest: &mut Manifest) -> Result<PathBuf> {
    manifest.sort_deterministic();
    let json = manifest.to_pretty_json()?;
    let path = manifest_path(output_dir);
    atomic_write_bytes(&path, json.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn sorts_and_round_trips_manifest_deterministically() {
        let dir = TempDir::new().unwrap();
        let mut manifest = Manifest {
            schema_version: 1,
            paperlink_version: "0.1.0".to_owned(),
            synced_at: "2026-12-23T13:45:00Z".to_owned(),
            git: None,
            metrics_sources: vec![
                MetricsSourceDigest {
                    source: "z.json".to_owned(),
                    sha256: "222".to_owned(),
                },
                MetricsSourceDigest {
                    source: "a.json".to_owned(),
                    sha256: "111".to_owned(),
                },
            ],
            artifacts: vec![
                ArtifactEntry {
                    category: ArtifactCategory::Tables,
                    source: "t.tex".to_owned(),
                    dest: "tables/t.tex".to_owned(),
                    sha256: "bbb".to_owned(),
                    bytes: 20,
                },
                ArtifactEntry {
                    category: ArtifactCategory::Figures,
                    source: "f.pdf".to_owned(),
                    dest: "figures/f.pdf".to_owned(),
                    sha256: "aaa".to_owned(),
                    bytes: 10,
                },
            ],
        };

        save_manifest(dir.path(), &mut manifest).unwrap();
        let loaded = load_manifest(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.metrics_sources[0].source, "a.json");
        assert_eq!(loaded.artifacts[0].dest, "figures/f.pdf");
        assert!(loaded.same_content(&manifest));

        let raw = fs::read_to_string(manifest_path(dir.path())).unwrap();
        assert!(!raw.contains('\r'));
        assert!(raw.ends_with('\n'));
    }
}
