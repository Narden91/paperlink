//! Error types and CLI exit-code mapping for `paperlink`.

use std::path::PathBuf;

use thiserror::Error;

/// Convenience result alias using [`PaperlinkError`].
pub type Result<T> = std::result::Result<T, PaperlinkError>;

/// Recoverable errors returned by `paperlink` operations.
#[derive(Debug, Error)]
pub enum PaperlinkError {
    /// Filesystem or OS I/O error with optional path context.
    #[error("{}", format_io_error(.path.as_ref(), .source))]
    Io {
        /// Path associated with the I/O failure, when known.
        path: Option<PathBuf>,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Failed to parse or validate a configuration file.
    #[error("invalid config at {}: {message}", .path.display())]
    ConfigParse {
        /// Path to the malformed configuration file.
        path: PathBuf,
        /// Parser or validation error message.
        message: String,
    },

    /// Unsupported `schema_version` in `sync.toml` or `MANIFEST.json`.
    #[error("unsupported schema_version {found} (expected {expected})")]
    UnsupportedSchemaVersion {
        /// Version found in the file.
        found: u32,
        /// Supported version.
        expected: u32,
    },

    /// Path escapes `code_dir` or `<paper_dir>/<output.dir>`.
    #[error("path traversal rejected for {}: {reason}", .path.display())]
    PathTraversal {
        /// Offending path.
        path: PathBuf,
        /// Explanation of why the path failed validation.
        reason: String,
    },

    /// Two sync rules resolved to the same destination path.
    #[error(
        "destination collision at {}: both {} and {} map to the same output",
        .dest.display(),
        .first.display(),
        .second.display()
    )]
    DestinationCollision {
        /// Colliding relative destination under `generated/`.
        dest: PathBuf,
        /// First source path that claimed `dest`.
        first: PathBuf,
        /// Conflicting second source path.
        second: PathBuf,
    },

    /// Declared source file does not exist in `code_dir`.
    #[error("missing source file: {}", .path.display())]
    MissingSource {
        /// Expected source path.
        path: PathBuf,
    },

    /// Glob rule matched zero files.
    #[error("glob pattern matched no files: {pattern}")]
    EmptyGlob {
        /// Glob pattern from `sync.toml`.
        pattern: String,
    },

    /// Glob syntax is invalid.
    #[error("invalid glob pattern `{pattern}`: {message}")]
    InvalidGlob {
        /// Invalid glob string.
        pattern: String,
        /// Compiler error message.
        message: String,
    },

    /// Glob rule used a file destination instead of a directory target.
    #[error(
        "glob pattern `{pattern}` requires a directory destination ending in `/` (got `{dest}`)"
    )]
    InvalidGlobDestination {
        /// Glob pattern from `sync.toml`.
        pattern: String,
        /// Invalid destination string.
        dest: String,
    },

    /// Two metric sources defined the same flattened key.
    #[error("duplicate metric key `{key}` defined in `{first_source}` and `{second_source}`")]
    DuplicateMetricKey {
        /// Duplicate metric key name.
        key: String,
        /// First source defining the key.
        first_source: String,
        /// Conflicting second source.
        second_source: String,
    },

    /// Metric key contains disallowed characters or is empty.
    #[error("invalid metric key `{key}`: {reason}")]
    InvalidMetricKey {
        /// Invalid metric key.
        key: String,
        /// Validation failure explanation.
        reason: String,
    },

    /// Failed to parse a metrics file (JSON, TOML, or CSV).
    #[error("failed to parse metrics file {}: {message}", .path.display())]
    MetricParse {
        /// Path to the metric file.
        path: PathBuf,
        /// Parse error message.
        message: String,
    },

    /// Requested manuscript template was not found.
    #[error("template not found: {name}")]
    TemplateNotFound {
        /// Requested template name.
        name: String,
    },

    /// Could not locate `sync.toml` in the directory or its ancestors.
    #[error("could not find sync.toml in {} or any parent directory", .start.display())]
    PaperRootNotFound {
        /// Starting search directory.
        start: PathBuf,
    },

    /// Specified `code_dir` does not exist or is not a directory.
    #[error("code directory does not exist or is not a directory: {}", .path.display())]
    CodeDirNotFound {
        /// Missing or invalid `code_dir`.
        path: PathBuf,
    },

    /// Neither `--code`, `PAPERLINK_CODE_DIR`, nor `.paperlink.local.toml` supplied a code directory.
    #[error(
        "code directory is not configured for {} (run `paperlink link <CODE_DIR>` or pass `--code`)",
        .paper_dir.display()
    )]
    CodeDirUnconfigured {
        /// Manuscript root missing `.paperlink.local.toml`.
        paper_dir: PathBuf,
    },

    /// Target directory for `paperlink init` is non-empty without `--force`.
    #[error(
        "target directory is not empty: {} (pass --force to initialize into an existing directory)",
        .path.display()
    )]
    TargetDirNotEmpty {
        /// Non-empty target path.
        path: PathBuf,
    },

    /// System `git` command failed during an operation such as `git init`.
    #[error("git command failed: {message}")]
    GitCommandFailed {
        /// Stderr or failure detail from `git`.
        message: String,
    },

    /// Failed to serialize or deserialize JSON output or manifest.
    #[error("json error: {message}")]
    Json {
        /// Serialization or deserialization message.
        message: String,
    },

    /// File watcher setup or runtime error.
    #[error("watch error: {message}")]
    Watch {
        /// Watcher failure description.
        message: String,
    },

    /// Policy error (`sync --strict`): `code_dir` is not a Git repository.
    #[error("strict sync failed: {} is not a git repository", .path.display())]
    NotAGitRepo {
        /// Path to `code_dir`.
        path: PathBuf,
    },

    /// Policy error (`sync --strict`): `code_dir` has no commits yet.
    #[error("strict sync failed: {} has no git commits", .path.display())]
    NoGitCommits {
        /// Path to `code_dir`.
        path: PathBuf,
    },

    /// Policy error (`sync --strict`): `code_dir` has uncommitted changes.
    #[error("strict sync failed: {} has uncommitted changes", .path.display())]
    DirtyCodeRepo {
        /// Path to `code_dir`.
        path: PathBuf,
    },

    /// Policy error (`status --check`): drift found between code, config, and generated files.
    #[error("drift detected: {summary}")]
    DriftDetected {
        /// Concise drift summary.
        summary: String,
    },

    /// Policy error (`verify`): missing keys/files, tampered manifest, or strict unused items.
    #[error("verification failed: {summary}")]
    VerificationFailed {
        /// Concise verification summary.
        summary: String,
    },
}

fn format_io_error(path: Option<&PathBuf>, source: &std::io::Error) -> String {
    match path {
        Some(p) => format!("I/O error at {}: {source}", p.display()),
        None => format!("I/O error: {source}"),
    }
}

impl PaperlinkError {
    /// Construct an I/O error attached to a path.
    #[must_use]
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: Some(path.into()),
            source,
        }
    }

    /// Construct an I/O error without a specific path.
    #[must_use]
    pub fn io_plain(source: std::io::Error) -> Self {
        Self::Io { path: None, source }
    }

    /// Map this error to the documented CLI exit code (`1` operational, `3` policy/verification).
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::NotAGitRepo { .. }
            | Self::NoGitCommits { .. }
            | Self::DirtyCodeRepo { .. }
            | Self::DriftDetected { .. }
            | Self::VerificationFailed { .. } => 3,
            Self::Io { .. }
            | Self::ConfigParse { .. }
            | Self::UnsupportedSchemaVersion { .. }
            | Self::PathTraversal { .. }
            | Self::DestinationCollision { .. }
            | Self::MissingSource { .. }
            | Self::EmptyGlob { .. }
            | Self::InvalidGlob { .. }
            | Self::InvalidGlobDestination { .. }
            | Self::DuplicateMetricKey { .. }
            | Self::InvalidMetricKey { .. }
            | Self::MetricParse { .. }
            | Self::TemplateNotFound { .. }
            | Self::PaperRootNotFound { .. }
            | Self::CodeDirNotFound { .. }
            | Self::CodeDirUnconfigured { .. }
            | Self::TargetDirNotEmpty { .. }
            | Self::GitCommandFailed { .. }
            | Self::Json { .. }
            | Self::Watch { .. } => 1,
        }
    }
}

impl From<walkdir::Error> for PaperlinkError {
    fn from(err: walkdir::Error) -> Self {
        let path = err.path().map(std::path::Path::to_path_buf);
        match err.into_io_error() {
            Some(source) => Self::Io { path, source },
            None => Self::Io {
                path,
                source: std::io::Error::other("directory walk failed"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_errors_return_exit_code_three() {
        let cases = [
            PaperlinkError::NotAGitRepo {
                path: PathBuf::from("code"),
            },
            PaperlinkError::NoGitCommits {
                path: PathBuf::from("code"),
            },
            PaperlinkError::DirtyCodeRepo {
                path: PathBuf::from("code"),
            },
            PaperlinkError::DriftDetected {
                summary: "1 file modified".to_owned(),
            },
            PaperlinkError::VerificationFailed {
                summary: "missing key".to_owned(),
            },
        ];
        for err in cases {
            assert_eq!(err.exit_code(), 3);
        }
    }

    #[test]
    fn operational_errors_return_exit_code_one() {
        let err = PaperlinkError::PathTraversal {
            path: PathBuf::from("../secret.pdf"),
            reason: "parent directory component".to_owned(),
        };
        assert_eq!(err.exit_code(), 1);
    }
}
