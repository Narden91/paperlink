mod common;

use std::fs;
use std::thread;
use std::time::Duration;

use common::{StudyFixture, git_commit_all, paperlink_cmd};
use predicates::prelude::*;

fn write_sync_toml(paper: &std::path::Path, content: &str) {
    fs::write(paper.join("sync.toml"), content).unwrap();
}

#[test]
fn sync_idempotency_preserves_mtimes_and_reports_unchanged() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    write_sync_toml(
        &paper,
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"
prune = true

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"

[tables]
"outputs/main_table.tex" = "tab_main.tex"

[metrics]
sources = ["outputs/metrics.json"]
"#,
    );

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success()
        .stdout(predicate::str::contains("CREATE"));

    let fig_dest = paper.join("generated/figures/fig_roc.pdf");
    let res_dest = paper.join("generated/results.tex");
    let mtime_fig_1 = fs::metadata(&fig_dest).unwrap().modified().unwrap();
    let mtime_res_1 = fs::metadata(&res_dest).unwrap().modified().unwrap();

    // Sleep briefly so any accidental rewrite would produce a strictly newer mtime.
    thread::sleep(Duration::from_millis(50));

    let out = paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap(), "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let report: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let actions = report["actions"].as_array().unwrap();
    assert!(!actions.is_empty());
    assert!(actions.iter().all(|a| a["action"] == "UNCHANGED"));
    assert_eq!(report["manifest_updated"], false);

    assert_eq!(
        fs::metadata(&fig_dest).unwrap().modified().unwrap(),
        mtime_fig_1
    );
    assert_eq!(
        fs::metadata(&res_dest).unwrap().modified().unwrap(),
        mtime_res_1
    );
}

#[test]
fn sync_strict_fails_with_exit_3_on_dirty_repo_without_writing() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    write_sync_toml(
        &paper,
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"
"#,
    );

    // Dirty a tracked file in code_dir.
    fs::write(fx.code_dir.join("README.md"), "# Modified\n").unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .code(3);

    assert!(!paper.join("generated").exists());
}

#[test]
fn sync_pruning_removes_stale_files_only_inside_generated() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    fs::write(paper.join("author_notes.tex"), "% keep me\n").unwrap();

    write_sync_toml(
        &paper,
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"
prune = true

[figures]
"outputs/roc_curve.pdf" = "sub/fig_roc.pdf"

[tables]
"outputs/main_table.tex" = "tab_main.tex"
"#,
    );

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .success();

    assert!(paper.join("generated/figures/sub/fig_roc.pdf").is_file());
    assert!(paper.join("generated/tables/tab_main.tex").is_file());

    // Remove the figure rule from sync.toml and re-sync.
    write_sync_toml(
        &paper,
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"
prune = true

[tables]
"outputs/main_table.tex" = "tab_main.tex"
"#,
    );

    // Dry run must report PRUNE without deleting yet.
    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap(), "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("PRUNE"));
    assert!(paper.join("generated/figures/sub/fig_roc.pdf").is_file());

    // Actual sync removes stale file and empty subdir, while keeping files outside generated/.
    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("PRUNE"));

    assert!(!paper.join("generated/figures/sub/fig_roc.pdf").exists());
    assert!(!paper.join("generated/figures").exists());
    assert!(paper.join("generated/tables/tab_main.tex").is_file());
    assert!(paper.join("author_notes.tex").is_file());

    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(paper.join("generated/MANIFEST.json")).unwrap())
            .unwrap();
    let dests: Vec<&str> = manifest["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["dest"].as_str().unwrap())
        .collect();
    assert!(!dests.contains(&"figures/sub/fig_roc.pdf"));
    assert!(dests.contains(&"tables/tab_main.tex"));
}

#[test]
fn sync_metrics_end_to_end_json_toml_csv_and_globs() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    fs::create_dir_all(fx.code_dir.join("outputs/ablation")).unwrap();
    fs::write(fx.code_dir.join("outputs/ablation/a.pdf"), b"%PDF-a").unwrap();
    fs::write(fx.code_dir.join("outputs/ablation/b.pdf"), b"%PDF-b").unwrap();
    fs::write(
        fx.code_dir.join("outputs/extra.toml"),
        "train_accuracy = 0.9421\nspecial = \"50% & a_b \\\\ c\"\n",
    )
    .unwrap();
    fs::write(
        fx.code_dir.join("outputs/stats.csv"),
        "key,value\np_value,0.00023\nerror_rate,0.00023\n",
    )
    .unwrap();
    fs::write(
        fx.code_dir.join("outputs/per_cohort.csv"),
        "cohort,auc\nukb,0.885\n",
    )
    .unwrap();
    git_commit_all(&fx.code_dir, "add ablation and metrics");

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    write_sync_toml(
        &paper,
        r#"
schema_version = 1

[output]
dir = "generated"
target = "both"
prune = true

[figures]
"outputs/ablation/*.pdf" = "ablation/"

[metrics]
sources = ["outputs/metrics.json", "outputs/extra.toml", "outputs/stats.csv"]
key_separator = "_"
latex_file = "results.tex"
typst_file = "results.typ"

[[metrics.csv_tables]]
source = "outputs/per_cohort.csv"
id_column = "cohort"
prefix = "cohort"

[metrics.format.test_auroc]
decimals = 3

[metrics.format.train_accuracy]
percent = true
decimals = 1

[metrics.format.n_samples]
thousands = ","

[metrics.format.p_value]
scientific = true
decimals = 1

[metrics.format.error_rate]
scientific = true
percent = true
decimals = 1
"#,
    );

    // Also test PAPERLINK_CODE_DIR override via Command::env (Rust 2024 safe).
    fs::remove_file(paper.join(".paperlink.local.toml")).unwrap();
    paperlink_cmd()
        .env("PAPERLINK_CODE_DIR", &fx.code_dir)
        .args(["sync", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success();

    assert!(paper.join("generated/figures/ablation/a.pdf").is_file());
    assert!(paper.join("generated/figures/ablation/b.pdf").is_file());

    let tex = fs::read_to_string(paper.join("generated/results.tex")).unwrap();
    assert!(tex.contains(r"\defres{cohort_ukb_auc}{0.885}"));
    assert!(tex.contains(r"\defres{error_rate}{\ensuremath{2.3 \times 10^{-2}}\%}"));
    assert!(tex.contains(r"\defres{n_samples}{12,400}"));
    assert!(tex.contains(r"\defres{p_value}{\ensuremath{2.3 \times 10^{-4}}}"));
    assert!(tex.contains(r"\defres{special}{50\% \& a\_b \textbackslash{} c}"));
    assert!(tex.contains(r"\defres{test_auroc}{0.914}"));
    assert!(tex.contains(r"\defres{train_accuracy}{94.2\%}"));
    assert!(!tex.contains('\r'));

    let typ = fs::read_to_string(paper.join("generated/results.typ")).unwrap();
    assert!(typ.contains("  cohort_ukb_auc: \"0.885\",\n"));
    assert!(typ.contains("  error_rate: \"2.3e-2%\",\n"));
    assert!(typ.contains("  n_samples: \"12,400\",\n"));
    assert!(typ.contains("  p_value: \"2.3e-4\",\n"));
    assert!(typ.contains("  test_auroc: \"0.914\",\n"));
    assert!(typ.contains("  train_accuracy: \"94.2%\",\n"));
    assert!(!typ.contains('\r'));
}
