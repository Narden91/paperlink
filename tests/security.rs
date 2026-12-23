mod common;

use std::fs;

use common::{StudyFixture, paperlink_cmd};
use predicates::prelude::*;

#[test]
fn rejects_source_and_destination_path_traversal() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    let outside = fx.root.path().join("outside.pdf");
    fs::write(&outside, b"secret").unwrap();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    // 1. Source traversal (`../outside.pdf`)
    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[figures]
"../outside.pdf" = "stolen.pdf"
"#,
    )
    .unwrap();
    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    // 2. Destination traversal (`../../escape.pdf`)
    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[figures]
"outputs/roc_curve.pdf" = "../../escape.pdf"
"#,
    )
    .unwrap();
    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    // 3. Output directory traversal (`../outside-gen`)
    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[output]
dir = "../outside-gen"
"#,
    )
    .unwrap();
    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    assert!(!paper.join("escape.pdf").exists());
    assert!(!fx.root.path().join("escape.pdf").exists());
    assert!(!fx.root.path().join("outside-gen").exists());
}

#[test]
fn rejects_duplicate_destination_collision_before_writing() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    fs::write(fx.code_dir.join("outputs/other.pdf"), b"%PDF-other").unwrap();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[figures]
"outputs/roc_curve.pdf" = "same.pdf"
"outputs/other.pdf" = "same.pdf"
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("collision"));

    assert!(!paper.join("generated").exists());
}

#[test]
fn rejects_symlink_or_junction_escaping_code_dir() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    let outside_dir = fx.root.path().join("outside_secret");
    fs::create_dir_all(&outside_dir).unwrap();
    let outside_file = outside_dir.join("secret.pdf");
    fs::write(&outside_file, b"%PDF-secret").unwrap();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    let file_link = fx.code_dir.join("outputs").join("escape_link.pdf");
    if create_file_symlink(&outside_file, &file_link) {
        fs::write(
            paper.join("sync.toml"),
            r#"
schema_version = 1
[figures]
"outputs/escape_link.pdf" = "escaped.pdf"
"#,
        )
        .unwrap();
        paperlink_cmd()
            .args(["sync", "--paper", paper.to_str().unwrap()])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("traversal"));
        assert!(!paper.join("generated/figures/escaped.pdf").exists());
        return;
    }

    // Fallback on unprivileged Windows: directory junction works without admin privileges
    // and still exercises canonical path boundary rejection.
    let dir_link = fx.code_dir.join("outputs").join("escape_dir");
    assert!(
        create_dir_junction(&outside_dir, &dir_link),
        "failed to create symlink or directory junction for escape test"
    );

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[figures]
"outputs/escape_dir/secret.pdf" = "escaped.pdf"
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    assert!(!paper.join("generated/figures/escaped.pdf").exists());
}

#[test]
fn rejects_output_dir_symlink_or_junction_escaping_paper_dir() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    let escape_target = fx.root.path().join("escaped_output");
    fs::create_dir_all(&escape_target).unwrap();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"
"#,
    )
    .unwrap();

    let gen_link = paper.join("generated");
    let linked = create_dir_link(&escape_target, &gen_link);
    assert!(
        linked,
        "failed to create symlink or junction for output dir test"
    );

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    assert!(!escape_target.join("MANIFEST.json").exists());
    assert!(!escape_target.join("figures").exists());
}

#[test]
fn init_rejects_symlink_dotdot_into_code_dir_and_never_creates_dirs_inside_code() {
    let fx = StudyFixture::new();
    let sub = fx.code_dir.join("outputs");
    let link_sub = fx.root.path().join("link_sub");
    assert!(
        create_dir_link(&sub, &link_sub),
        "failed to create symlink or junction for init boundary test"
    );

    // Scenario A: link_sub -> code_dir/outputs, so link_sub/../inside lands in code_dir/inside.
    let via_symlink = link_sub.join("..").join("inside-paper");
    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--paper",
            via_symlink.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));
    assert!(!fx.code_dir.join("inside-paper").exists());

    // Scenario B: code_dir/nonexistent/../../clean-paper must never create code_dir/nonexistent.
    let via_nonexistent = fx
        .code_dir
        .join("nonexistent")
        .join("..")
        .join("..")
        .join("clean-paper");
    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--paper",
            via_nonexistent.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();
    assert!(!fx.code_dir.join("nonexistent").exists());
    assert!(
        fx.root
            .path()
            .join("clean-paper")
            .join("sync.toml")
            .is_file()
    );
}

#[test]
fn init_force_rejects_symlink_inside_paper_dir_pointing_to_code_dir() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    fs::create_dir_all(&paper).unwrap();

    let sections_link = paper.join("sections");
    assert!(
        create_dir_link(&fx.code_dir, &sections_link),
        "failed to create symlink or junction for init --force test"
    );

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--paper",
            paper.to_str().unwrap(),
            "--force",
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    assert!(!fx.code_dir.join("01_introduction.tex").exists());
}

#[test]
fn sync_dry_run_and_verify_reject_symlink_inside_output_dir() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    let outside_dir = fx.root.path().join("outside_verify");
    fs::create_dir_all(&outside_dir).unwrap();
    fs::write(outside_dir.join("fig_roc.pdf"), b"%PDF-outside").unwrap();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1
[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"
"#,
    )
    .unwrap();

    fs::create_dir_all(paper.join("generated")).unwrap();
    let figs_link = paper.join("generated").join("figures");
    assert!(
        create_dir_link(&outside_dir, &figs_link),
        "failed to create symlink or junction inside generated/"
    );

    // Dry-run sync must reject escaping destination symlinks before reading them.
    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap(), "--dry-run"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));

    // Standalone verify must also reject escaping symlinks inside generated/.
    fs::write(
        paper.join("generated/MANIFEST.json"),
        r#"{
  "schema_version": 1,
  "paperlink_version": "0.1.0",
  "synced_at": "2026-12-23T13:45:00Z",
  "git": null,
  "metrics_sources": [],
  "artifacts": [
    {
      "category": "figures",
      "source": "outputs/roc_curve.pdf",
      "dest": "figures/fig_roc.pdf",
      "sha256": "0000",
      "bytes": 12
    }
  ]
}
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("traversal"));
}

fn create_dir_link(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link).is_ok() || create_dir_junction(target, link)
    }
}

fn create_file_symlink(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
}

fn create_dir_junction(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = (target, link);
        false
    }
}
