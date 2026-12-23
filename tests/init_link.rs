mod common;

use std::fs;

use common::{StudyFixture, git_status_porcelain, paperlink_cmd, snapshot_tree};
use predicates::prelude::*;

#[test]
fn init_creates_manuscript_and_leaves_code_dir_untouched() {
    let fx = StudyFixture::new();
    let before_files = snapshot_tree(&fx.code_dir);
    let before_git = git_status_porcelain(&fx.code_dir);

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("paperlink sync"));

    // Invariant 1: exact equality of files and git status in code_dir.
    assert_eq!(snapshot_tree(&fx.code_dir), before_files);
    assert_eq!(git_status_porcelain(&fx.code_dir), before_git);

    let paper = fx.paper_dir();
    assert!(paper.join("main.tex").is_file());
    assert!(paper.join("sync.toml").is_file());
    assert!(paper.join(".paperlink.local.toml").is_file());
    assert!(paper.join(".git").is_dir());

    let local = fs::read_to_string(paper.join(".paperlink.local.toml")).unwrap();
    assert!(local.contains("../my-study"));

    let main_tex = fs::read_to_string(paper.join("main.tex")).unwrap();
    assert!(main_tex.contains(r"\title{my-study}"));
    assert!(!main_tex.contains("{{study_name}}"));

    let ws_path = fx.root.path().join("my-study.code-workspace");
    assert!(ws_path.is_file());
    let ws: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&ws_path).unwrap()).unwrap();
    assert_eq!(ws["folders"][0]["name"], "code");
    assert_eq!(ws["folders"][0]["path"], "my-study");
    assert_eq!(ws["folders"][1]["name"], "paper");
    assert_eq!(ws["folders"][1]["path"], "my-study-paper");
}

#[test]
fn init_typst_template_and_force_preserves_existing_author_files() {
    let fx = StudyFixture::new();
    let paper = fx.root.path().join("custom-paper");
    fs::create_dir_all(&paper).unwrap();
    fs::write(paper.join("main.typ"), "// Author prose kept\n").unwrap();

    // Without --force, non-empty directory fails with exit code 1.
    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--paper",
            paper.to_str().unwrap(),
            "--template",
            "typst-article",
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .code(1);

    // With --force, existing main.typ is preserved while missing template files are created.
    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--paper",
            paper.to_str().unwrap(),
            "--template",
            "typst-article",
            "--no-git",
            "--no-workspace",
            "--force",
        ])
        .assert()
        .success();

    assert_eq!(
        fs::read_to_string(paper.join("main.typ")).unwrap(),
        "// Author prose kept\n"
    );
    assert!(paper.join("sync.toml").is_file());
    assert!(!paper.join(".git").exists());
}

#[test]
fn link_updates_local_config_and_warns_when_gitignore_missing_entry() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();
    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    let second_code = fx.root.path().join("other-code");
    fs::create_dir_all(&second_code).unwrap();

    // Remove .paperlink.local.toml from .gitignore to test warning.
    fs::write(paper.join(".gitignore"), "build/\n").unwrap();

    paperlink_cmd()
        .args([
            "link",
            second_code.to_str().unwrap(),
            "--paper",
            paper.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(".paperlink.local.toml"));

    let local = fs::read_to_string(paper.join(".paperlink.local.toml")).unwrap();
    assert!(local.contains("../other-code"));
}

#[test]
fn template_subcommands_list_and_show_builtins() {
    paperlink_cmd()
        .args(["template", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("latex-article"))
        .stdout(predicate::str::contains("typst-article"));

    paperlink_cmd()
        .args(["template", "show", "latex-article"])
        .assert()
        .success()
        .stdout(predicate::str::contains("main.tex"))
        .stdout(predicate::str::contains("sync.toml"));
}

#[test]
fn wizard_cli_creates_manuscript_interactively_without_touching_code_dir() {
    let fx = StudyFixture::new();
    let before_files = snapshot_tree(&fx.code_dir);
    let dest_parent = fx.root.path().join("manuscripts");
    fs::create_dir_all(&dest_parent).unwrap();

    let stdin_input = format!(
        "{}\nguided-study\n{}\nguided-paper\n1\nn\nn\ny\ny\n",
        fx.code_dir.display(),
        dest_parent.display()
    );

    paperlink_cmd()
        .args(["wizard"])
        .write_stdin(stdin_input)
        .assert()
        .success()
        .stdout(predicate::str::contains("Initialized manuscript"))
        .stdout(predicate::str::contains("Initial sync completed"));

    assert_eq!(snapshot_tree(&fx.code_dir), before_files);
    let paper = dest_parent.join("guided-paper");
    assert!(paper.join("main.tex").is_file());
    assert!(paper.join("generated/results.tex").is_file());
    assert!(paper.join("generated/MANIFEST.json").is_file());
}

#[test]
fn select_cli_configures_sync_toml_and_syncs_without_touching_code_dir() {
    let fx = StudyFixture::new();
    let before_files = snapshot_tree(&fx.code_dir);
    let before_git = git_status_porcelain(&fx.code_dir);
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    // Select all discovered artifacts (main_table.tex, metrics.json, roc_curve.pdf), save, and sync.
    paperlink_cmd()
        .args(["select", "--paper", paper.to_str().unwrap()])
        .write_stdin("a\ns\ny\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("Updated"))
        .stdout(predicate::str::contains("Sync completed"));

    // Invariant 1: code_dir remains completely untouched.
    assert_eq!(snapshot_tree(&fx.code_dir), before_files);
    assert_eq!(git_status_porcelain(&fx.code_dir), before_git);

    assert!(paper.join("generated/figures/roc_curve.pdf").is_file());
    assert!(paper.join("generated/tables/main_table.tex").is_file());
    let tex = fs::read_to_string(paper.join("generated/results.tex")).unwrap();
    assert!(tex.contains(r"\defres{test_auroc}{0.9142}"));
    assert!(tex.contains(r"\defres{n_samples}{12400}"));
}
