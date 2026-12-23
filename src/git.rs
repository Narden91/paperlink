//! Read-only Git metadata inspection and remote URL credential sanitization.

use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::error::{PaperlinkError, Result};

/// Git metadata recorded in `MANIFEST.json` and generated result headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitMetadata {
    /// Full 40-character commit SHA of `HEAD`, or `None` for a repo with no commits yet.
    pub commit: Option<String>,
    /// Current branch name (or `"HEAD"` when detached).
    pub branch: Option<String>,
    /// `true` if `git status --porcelain` reports modified, staged, or untracked files.
    pub dirty: bool,
    /// Sanitized `origin` remote URL with any embedded credentials removed.
    pub remote_url: Option<String>,
}

impl GitMetadata {
    /// Return a short 8-character commit prefix if a commit exists.
    #[must_use]
    pub fn short_commit(&self) -> Option<&str> {
        self.commit.as_deref().map(|sha| {
            let end = sha.char_indices().nth(8).map_or(sha.len(), |(idx, _)| idx);
            &sha[..end]
        })
    }

    /// Format a one-line comment label such as `a1b2c3d4 (clean)`.
    #[must_use]
    pub fn header_label(&self) -> String {
        let state = if self.dirty { "dirty" } else { "clean" };
        match self.short_commit() {
            Some(short) => format!("{short} ({state})"),
            None => format!("unborn ({state})"),
        }
    }
}

/// Inspect Git metadata for `dir` without modifying the repository.
///
/// Returns `Ok(None)` when `dir` is not inside a Git working tree or `git` is unavailable.
pub fn inspect_git(dir: &Path) -> Result<Option<GitMetadata>> {
    let Some(inside) = run_git_stdout(dir, &["rev-parse", "--is-inside-work-tree"]) else {
        return Ok(None);
    };
    if inside.trim() != "true" {
        return Ok(None);
    }

    let commit = run_git_stdout(dir, &["rev-parse", "HEAD"])
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let branch = run_git_stdout(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        .or_else(|| run_git_stdout(dir, &["symbolic-ref", "--short", "HEAD"]))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let dirty = run_git_dirty(dir)?;

    let remote_url = run_git_stdout(dir, &["remote", "get-url", "origin"])
        .map(|s| sanitize_remote_url(s.trim()))
        .filter(|s| !s.is_empty());

    Ok(Some(GitMetadata {
        commit,
        branch,
        dirty,
        remote_url,
    }))
}

/// Verify strict Git preconditions (`sync --strict`) before writing to disk.
pub fn require_strict_git(code_dir: &Path, git: Option<&GitMetadata>) -> Result<()> {
    let Some(meta) = git else {
        return Err(PaperlinkError::NotAGitRepo {
            path: code_dir.to_path_buf(),
        });
    };
    if meta.commit.is_none() {
        return Err(PaperlinkError::NoGitCommits {
            path: code_dir.to_path_buf(),
        });
    }
    if meta.dirty {
        return Err(PaperlinkError::DirtyCodeRepo {
            path: code_dir.to_path_buf(),
        });
    }
    Ok(())
}

/// Initialize a new Git repository inside `paper_dir` (never called on `code_dir`).
pub fn git_init(paper_dir: &Path) -> Result<()> {
    let mut cmd = git_command();
    let output = cmd
        .arg("init")
        .current_dir(paper_dir)
        .output()
        .map_err(|e| PaperlinkError::GitCommandFailed {
            message: format!("failed to run `git init`: {e}"),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(PaperlinkError::GitCommandFailed {
            message: if stderr.is_empty() {
                format!("`git init` exited with {}", output.status)
            } else {
                stderr
            },
        });
    }
    Ok(())
}

/// Strip embedded `user:password@` or `token@` credentials from a Git remote URL.
///
/// Preserves standard SCP-style SSH URLs such as `git@github.com:owner/repo.git`.
#[must_use]
pub fn sanitize_remote_url(url: &str) -> String {
    if let Some(scheme_pos) = url.find("://") {
        let after_scheme = scheme_pos + 3;
        let rest = &url[after_scheme..];
        let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..auth_end];
        if let Some(at_pos) = authority.rfind('@') {
            let mut out = String::with_capacity(url.len());
            out.push_str(&url[..after_scheme]);
            out.push_str(&authority[at_pos + 1..]);
            out.push_str(&rest[auth_end..]);
            return out;
        }
        return url.to_owned();
    }

    // Handle SCP-style remotes that mistakenly embed `user:password@host:path`.
    // Only strip when `:` precedes the first `@` (credentials before host), then stop
    // at the first `:` after that `@` so `@` and `:` characters in the path stay intact.
    let host_boundary = url.find('/').unwrap_or(url.len());
    let prefix = &url[..host_boundary];
    if let (Some(first_colon), Some(first_at)) = (prefix.find(':'), prefix.find('@')) {
        if first_colon < first_at {
            if let Some(rel_host_colon) = prefix[first_at + 1..].find(':') {
                let host_colon = first_at + 1 + rel_host_colon;
                let authority = &prefix[..host_colon];
                if let Some(at_pos) = authority.rfind('@') {
                    return url[at_pos + 1..].to_owned();
                }
            }
        }
    }

    url.to_owned()
}

fn run_git_dirty(dir: &Path) -> Result<bool> {
    let mut cmd = git_command();
    let output = cmd
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain"])
        .output()
        .map_err(|e| PaperlinkError::GitCommandFailed {
            message: format!("failed to run `git status --porcelain`: {e}"),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(PaperlinkError::GitCommandFailed {
            message: if stderr.is_empty() {
                format!("`git status --porcelain` exited with {}", output.status)
            } else {
                stderr
            },
        });
    }

    Ok(output.stdout.iter().any(|b| !b.is_ascii_whitespace()))
}

fn run_git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = git_command();
    let output = cmd
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    String::from_utf8(output.stdout).ok()
}

fn git_command() -> Command {
    // Suppress transient console windows when invoked from a GUI subsystem binary on Windows.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("git");
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new("git")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_credentials_from_http_and_ssh_scheme_urls() {
        assert_eq!(
            sanitize_remote_url("https://alice:s3cr3t@github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("https://ghp_token123@github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("https://alice:p@ss@github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("ssh://user:pass@git.example.org:2222/team/study.git"),
            "ssh://git.example.org:2222/team/study.git"
        );
    }

    #[test]
    fn preserves_clean_urls_and_standard_scp_ssh() {
        assert_eq!(
            sanitize_remote_url("https://github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("git@github.com:org/repo.git"),
            "git@github.com:org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("user:secret@github.com:org/repo.git"),
            "github.com:org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("user:p@ss@github.com:org@1/repo.git"),
            "github.com:org@1/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("user:p@ss@github.com:team@1:sub/repo.git"),
            "github.com:team@1:sub/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("user:p:s@github.com:org/repo.git"),
            "github.com:org/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("git@github.com:org@1/repo.git"),
            "git@github.com:org@1/repo.git"
        );
        assert_eq!(
            sanitize_remote_url("git@github.com:repo@v1"),
            "git@github.com:repo@v1"
        );
        assert_eq!(
            sanitize_remote_url("git@github.com:team@1:sub/repo.git"),
            "git@github.com:team@1:sub/repo.git"
        );
    }

    #[test]
    fn short_commit_handles_multibyte_utf8_without_panicking() {
        let meta = GitMetadata {
            commit: Some("αβγδεζηθικλ".to_owned()),
            branch: None,
            dirty: false,
            remote_url: None,
        };
        assert_eq!(meta.short_commit(), Some("αβγδεζηθ"));
    }

    #[test]
    fn require_strict_git_checks_all_conditions() {
        let path = Path::new("code");
        assert!(matches!(
            require_strict_git(path, None),
            Err(PaperlinkError::NotAGitRepo { .. })
        ));

        let unborn = GitMetadata {
            commit: None,
            branch: Some("main".to_owned()),
            dirty: false,
            remote_url: None,
        };
        assert!(matches!(
            require_strict_git(path, Some(&unborn)),
            Err(PaperlinkError::NoGitCommits { .. })
        ));

        let dirty = GitMetadata {
            commit: Some("a1b2c3d4e5f6789012345678901234567890abcd".to_owned()),
            branch: Some("main".to_owned()),
            dirty: true,
            remote_url: None,
        };
        assert!(matches!(
            require_strict_git(path, Some(&dirty)),
            Err(PaperlinkError::DirtyCodeRepo { .. })
        ));

        let clean = GitMetadata {
            commit: Some("a1b2c3d4e5f6789012345678901234567890abcd".to_owned()),
            branch: Some("main".to_owned()),
            dirty: false,
            remote_url: None,
        };
        assert!(require_strict_git(path, Some(&clean)).is_ok());
    }
}
