//! Shared temporary Git repository fixtures and assertion helpers for integration tests.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use assert_cmd::Command as AssertCommand;
use tempfile::TempDir;
use walkdir::WalkDir;

/// Create a `paperlink` CLI command bound to the compiled test binary.
pub fn paperlink_cmd() -> AssertCommand {
    AssertCommand::new(assert_cmd::cargo::cargo_bin!("paperlink"))
}

/// Fixture holding a temporary workspace with a clean Git `study-code` repo.
pub struct StudyFixture {
    pub root: TempDir,
    pub code_dir: PathBuf,
}

impl StudyFixture {
    /// Create a temp directory containing a `my-study` Git repository with one initial commit.
    pub fn new() -> Self {
        let root = TempDir::new().unwrap();
        let code_dir = root.path().join("my-study");
        fs::create_dir_all(code_dir.join("outputs")).unwrap();
        fs::write(code_dir.join("README.md"), "# Study\n").unwrap();
        fs::write(code_dir.join("outputs/roc_curve.pdf"), b"%PDF-1.4\nroc\n").unwrap();
        fs::write(
            code_dir.join("outputs/main_table.tex"),
            "\\begin{tabular}{ll}\nA & 1 \\\\\n\\end{tabular}\n",
        )
        .unwrap();
        fs::write(
            code_dir.join("outputs/metrics.json"),
            r#"{"test": {"auroc": 0.9142}, "n_samples": 12400}"#,
        )
        .unwrap();

        init_git_repo(&code_dir);
        git_commit_all(&code_dir, "initial commit");

        Self { root, code_dir }
    }

    pub fn paper_dir(&self) -> PathBuf {
        self.root.path().join("my-study-paper")
    }
}

pub fn init_git_repo(dir: &Path) {
    run_git(dir, &["init"]);
    run_git(dir, &["config", "user.email", "test@example.com"]);
    run_git(dir, &["config", "user.name", "Test User"]);
}

pub fn git_commit_all(dir: &Path, message: &str) {
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-m", message]);
}

pub fn git_status_porcelain(dir: &Path) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(out.status.success(), "git status failed");
    String::from_utf8(out.stdout).unwrap()
}

pub fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Capture a deterministic map of every file path and its bytes inside `dir` (excluding `.git`).
pub fn snapshot_tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut snap = BTreeMap::new();
    for entry in WalkDir::new(dir).follow_links(false) {
        let entry = entry.unwrap();
        if entry.path().components().any(|c| c.as_os_str() == ".git") {
            continue;
        }
        if entry.file_type().is_file() {
            let rel = entry
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = fs::read(entry.path()).unwrap();
            snap.insert(rel, bytes);
        }
    }
    snap
}
