mod common;

use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use common::{StudyFixture, paperlink_cmd};
use paperlink::cli::WatchArgs;
use paperlink::watch::run_watch_until;
use predicates::prelude::*;

#[test]
fn status_check_detects_source_modification_and_exits_3() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"

[metrics]
sources = ["outputs/metrics.json"]
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .success();

    // Clean state passes `status --check` with exit code 0.
    paperlink_cmd()
        .args(["status", "--paper", paper.to_str().unwrap(), "--check"])
        .assert()
        .success()
        .stdout(predicate::str::contains("UP_TO_DATE"));

    // Modify figure in code_dir without syncing.
    fs::write(
        fx.code_dir.join("outputs/roc_curve.pdf"),
        b"%PDF-1.4\nchanged\n",
    )
    .unwrap();

    let out = paperlink_cmd()
        .args([
            "status",
            "--paper",
            paper.to_str().unwrap(),
            "--check",
            "--json",
        ])
        .assert()
        .code(3)
        .get_output()
        .stdout
        .clone();

    let report: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(report["has_drift"], true);
    let items = report["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["dest"] == "figures/fig_roc.pdf" && i["state"] == "SOURCE_MODIFIED")
    );
}

#[test]
fn verify_works_standalone_after_deleting_code_dir_and_catches_missing_and_tamper() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"

[tables]
"outputs/main_table.tex" = "tab_main.tex"

[metrics]
sources = ["outputs/metrics.json"]
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .success();

    // Reference all keys and artifacts, plus a commented-out invalid key that must be ignored.
    fs::write(
        paper.join("sections/01_introduction.tex"),
        r#"
\section{Results}
AUROC is \res{test_auroc} across \res{n_samples} samples. % \res{commented_key}
\includegraphics[width=\linewidth]{generated/figures/fig_roc}
\input{generated/tables/tab_main}
"#,
    )
    .unwrap();

    // Delete `code_dir` completely — verify must work standalone!
    fs::remove_dir_all(&fx.code_dir).unwrap();
    assert!(!fx.code_dir.exists());

    // Valid manuscript passes both normal and `--strict` verification.
    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success();

    // Add undefined macro key -> exit code 3.
    fs::write(
        paper.join("sections/01_introduction.tex"),
        r#"
\section{Results}
Missing: \res{undefined_key}
\includegraphics{generated/figures/fig_roc}
\input{generated/tables/tab_main}
"#,
    )
    .unwrap();
    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(3)
        .stdout(predicate::str::contains("undefined_key"));

    // Restore valid section, then tamper with a generated file manually -> exit code 3.
    fs::write(
        paper.join("sections/01_introduction.tex"),
        r#"
\section{Results}
AUROC is \res{test_auroc} across \res{n_samples} samples.
\includegraphics{generated/figures/fig_roc}
\input{generated/tables/tab_main}
"#,
    )
    .unwrap();
    fs::write(
        paper.join("generated/figures/fig_roc.pdf"),
        b"%PDF-tampered",
    )
    .unwrap();
    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(3)
        .stdout(predicate::str::contains("TAMPER"));
}

#[test]
fn verify_scans_typst_comments_macros_and_images() {
    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args([
            "init",
            fx.code_dir.to_str().unwrap(),
            "--template",
            "typst-article",
            "--no-git",
            "--no-workspace",
        ])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1

[output]
dir = "generated"
target = "typst"

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"

[metrics]
sources = ["outputs/metrics.json"]
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap()])
        .assert()
        .success();

    fs::write(
        paper.join("main.typ"),
        r#"
#import "generated/results.typ": results, res
// res("ignored_line_comment")
/* results.ignored_block_comment */
AUROC is #res("test_auroc") with #results.n_samples samples.
#image("generated/figures/fig_roc.pdf")
"#,
    )
    .unwrap();

    fs::remove_dir_all(&fx.code_dir).unwrap();

    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success();

    // Subdirectory Typst chapter using `../generated/...`, `/generated/...`, and code string literals.
    fs::create_dir_all(paper.join("chapters")).unwrap();
    fs::write(
        paper.join("main.typ"),
        r#"
#let label = "ignore results.nonexistent and res(\"nonexistent\")"
#include "chapters/results.typ"
"#,
    )
    .unwrap();
    fs::write(
        paper.join("chapters/results.typ"),
        r#"
#import "../generated/results.typ": results, res
AUROC is #res("test_auroc") across #results.n_samples samples.
#image("/generated/figures/fig_roc.pdf")
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success();

    fs::write(
        paper.join("main.typ"),
        r#"
#import "generated/results.typ": results, res
Broken: #results.at("missing_typst_key")
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap()])
        .assert()
        .code(3)
        .stdout(predicate::str::contains("missing_typst_key"));
}

#[test]
fn watch_debounces_burst_edits_and_exits_cleanly() {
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

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"

[figures]
"outputs/roc_curve.pdf" = "fig_roc.pdf"
"#,
    )
    .unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_worker = Arc::clone(&stop);
    let paper_clone = paper.clone();

    let handle = thread::spawn(move || {
        let args = WatchArgs {
            paper: Some(paper_clone.clone()),
            code: None,
            debounce_ms: 150,
            strict: false,
        };
        run_watch_until(&args, &paper_clone, None, stop_worker)
    });

    // Wait for initial sync to finish creating generated/figures/fig_roc.pdf.
    let gen_fig = paper.join("generated/figures/fig_roc.pdf");
    for _ in 0..40 {
        if gen_fig.is_file() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        gen_fig.is_file(),
        "initial watch sync did not create figure"
    );

    // Allow watcher registration to settle, then fire a burst of rapid writes.
    thread::sleep(Duration::from_millis(150));
    for i in 0..5 {
        fs::write(
            fx.code_dir.join("outputs/roc_curve.pdf"),
            format!("%PDF-1.4\nburst-{i}\n"),
        )
        .unwrap();
        thread::sleep(Duration::from_millis(15));
    }

    // Wait for debounced sync to reflect the final write.
    let mut updated = false;
    for _ in 0..60 {
        if fs::read(&gen_fig).ok().as_deref() == Some(b"%PDF-1.4\nburst-4\n") {
            updated = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    stop.store(true, Ordering::SeqCst);
    let stats = handle.join().unwrap().unwrap();

    assert!(updated, "watcher did not sync burst edits to generated/");
    assert!(stats.successful_syncs >= 2);
    // Debouncing should coalesce the 5 rapid writes into fewer sync runs than 6.
    assert!(
        stats.sync_runs <= 4,
        "expected debouncing to coalesce burst writes, got {} runs",
        stats.sync_runs
    );
}

#[test]
fn latexmk_smoke_compiles_initialized_and_synced_manuscript() {
    let has_latexmk = Command::new("latexmk")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    let has_pdflatex = Command::new("pdflatex")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !(has_latexmk && has_pdflatex) {
        return;
    }

    let fx = StudyFixture::new();
    let paper = fx.paper_dir();

    paperlink_cmd()
        .args(["init", fx.code_dir.to_str().unwrap(), "--no-workspace"])
        .assert()
        .success();

    fs::write(
        paper.join("sync.toml"),
        r#"
schema_version = 1

[output]
dir = "generated"
target = "latex"

[tables]
"outputs/main_table.tex" = "tab_main.tex"

[metrics]
sources = ["outputs/metrics.json"]

[metrics.format.test_auroc]
decimals = 3

[metrics.format.n_samples]
thousands = ","
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["sync", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success();

    fs::write(
        paper.join("sections/01_introduction.tex"),
        r#"
\section{Introduction}
We evaluate on \res{n_samples} samples and achieve AUROC \res{test_auroc}~\cite{paperlink_placeholder}.

\begin{table}[ht]
\centering
\input{generated/tables/tab_main}
\end{table}
"#,
    )
    .unwrap();

    paperlink_cmd()
        .args(["verify", "--paper", paper.to_str().unwrap(), "--strict"])
        .assert()
        .success();

    let out = Command::new("latexmk")
        .args(["-pdf", "-interaction=nonstopmode", "main.tex"])
        .current_dir(&paper)
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "latexmk failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(paper.join("build/main.pdf").is_file());
}
