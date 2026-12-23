#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

use clap::Parser;
use paperlink::cli::{Cli, Commands, InitArgs, SelectArgs, TemplateCommand};
use paperlink::config::CODE_DIR_ENV_VAR;
use paperlink::error::PaperlinkError;
use paperlink::init::{InitReport, run_init, run_link};
use paperlink::interactive::{SelectOutcome, WizardOutcome, run_init_wizard, run_select_wizard};
use paperlink::status::{compute_status, enforce_status_check};
use paperlink::sync::run_sync;
use paperlink::templates::{list_templates, resolve_template, user_templates_dir};
use paperlink::verify::{compute_verify, enforce_verify_report};
use paperlink::watch::run_watch;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            let code = u8::try_from(err.exit_code()).unwrap_or(1);
            ExitCode::from(code)
        }
    }
}

fn run(cli: Cli) -> paperlink::Result<()> {
    let cwd = std::env::current_dir().map_err(PaperlinkError::io_plain)?;
    let env_code_dir = std::env::var(CODE_DIR_ENV_VAR).ok();

    match cli.command {
        Commands::Init(args) => {
            if args.interactive {
                run_interactive_cli(&args, &cwd)
            } else {
                let report = run_init(&args, None)?;
                print_init_report(&report);
                Ok(())
            }
        }
        Commands::Wizard(args) => {
            let defaults = InitArgs {
                code_dir: args.code_dir,
                paper: None,
                template: "latex-article".to_owned(),
                name: None,
                no_git: false,
                no_workspace: false,
                force: false,
                interactive: true,
            };
            run_interactive_cli(&defaults, &cwd)
        }
        Commands::Link(args) => {
            let report = run_link(&args, &cwd)?;
            println!(
                "Linked {} -> {} ({})",
                report.paper_dir.display(),
                report.stored_code_dir,
                report.local_config.display()
            );
            if !report.gitignore_has_local_config {
                eprintln!(
                    "warning: .gitignore in {} does not list .paperlink.local.toml",
                    report.paper_dir.display()
                );
            }
            Ok(())
        }
        Commands::Select(args) => run_select_cli(&args, &cwd, env_code_dir.as_deref()),
        Commands::Sync(args) => {
            let report = run_sync(&args, &cwd, env_code_dir.as_deref())?;
            if args.json {
                print_json(&report)?;
            } else {
                if report.dry_run {
                    println!("Dry run (no files modified):");
                }
                for item in &report.actions {
                    match &item.source {
                        Some(src) if !src.is_empty() => {
                            println!("{:<9} {} <- {}", item.action.as_str(), item.dest, src);
                        }
                        _ => {
                            println!("{:<9} {}", item.action.as_str(), item.dest);
                        }
                    }
                }
            }
            Ok(())
        }
        Commands::Status(args) => {
            let report = compute_status(&args, &cwd, env_code_dir.as_deref())?;
            if args.json {
                print_json(&report)?;
            } else {
                let git_state = if report.git.drifted {
                    "DRIFTED"
                } else {
                    "UP_TO_DATE"
                };
                println!("GIT       {git_state}");
                if !report.manifest_present {
                    println!("MANIFEST  MISSING");
                }
                for item in &report.items {
                    println!(
                        "{:<19} {} <- {}",
                        item.state.as_str(),
                        item.dest,
                        item.source
                    );
                }
            }
            if args.check {
                enforce_status_check(&report)?;
            }
            Ok(())
        }
        Commands::Verify(args) => {
            let report = compute_verify(&args, &cwd)?;
            if args.json {
                print_json(&report)?;
            } else {
                if !report.manifest_present {
                    println!("ERROR   MANIFEST.json is missing");
                }
                for missing in &report.missing_manifest_files {
                    println!("MISSING {missing}");
                }
                for tampered in &report.tampered_files {
                    println!(
                        "TAMPER  {} (expected {}, found {})",
                        tampered.dest, tampered.expected_sha256, tampered.actual_sha256
                    );
                }
                for m in &report.missing_macro_keys {
                    println!(
                        "KEY     {}:{}: undefined key `{}`",
                        m.file, m.line, m.target
                    );
                }
                for a in &report.missing_artifact_refs {
                    println!(
                        "ASSET   {}:{}: missing artifact `{}`",
                        a.file, a.line, a.target
                    );
                }
                for k in &report.unused_keys {
                    println!("UNUSED  key `{k}`");
                }
                for f in &report.unused_artifacts {
                    println!("UNUSED  file `{f}`");
                }
                if report.ok {
                    println!("OK      manuscript verification passed");
                }
            }
            enforce_verify_report(&report, args.strict)
        }
        Commands::Watch(args) => {
            let _ = run_watch(&args, &cwd, env_code_dir.as_deref())?;
            Ok(())
        }
        Commands::Template(args) => match args.command {
            TemplateCommand::List => {
                for (name, source) in list_templates(None)? {
                    println!("{name}\t{}", source.as_str());
                }
                Ok(())
            }
            TemplateCommand::Path => match user_templates_dir(None) {
                Some(path) => {
                    println!("{}", path.display());
                    Ok(())
                }
                None => Err(PaperlinkError::Io {
                    path: None,
                    source: std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "could not determine user config directory",
                    ),
                }),
            },
            TemplateCommand::Show { name } => {
                let tpl = resolve_template(&name, None)?;
                println!("{} ({})", tpl.name, tpl.source.as_str());
                for file in tpl.files {
                    println!("  {}", file.rel_path);
                }
                Ok(())
            }
        },
    }
}

fn run_interactive_cli(defaults: &InitArgs, cwd: &std::path::Path) -> paperlink::Result<()> {
    let outcome = {
        let stdin = io::stdin();
        let stdout = io::stdout();
        let mut reader = stdin.lock();
        let mut writer = stdout.lock();
        run_init_wizard(&mut reader, &mut writer, defaults, cwd, None)?
    };

    match outcome {
        WizardOutcome::Completed(done) => {
            println!();
            print_init_report(&done.init);
            if let Some(sync_report) = done.sync {
                println!(
                    "Initial sync completed ({} item(s)).",
                    sync_report.actions.len()
                );
            }
            Ok(())
        }
        WizardOutcome::Cancelled => {
            println!("Cancelled. No files were created.");
            Ok(())
        }
    }
}

fn run_select_cli(
    args: &SelectArgs,
    cwd: &std::path::Path,
    env_code_dir: Option<&str>,
) -> paperlink::Result<()> {
    let outcome = {
        let stdin = io::stdin();
        let stdout = io::stdout();
        let mut reader = stdin.lock();
        let mut writer = stdout.lock();
        run_select_wizard(&mut reader, &mut writer, args, cwd, env_code_dir)?
    };

    match outcome {
        SelectOutcome::Saved(done) => {
            println!(
                "Updated {} ({} figure(s), {} table(s), {} file(s), {} metric source(s)).",
                done.sync_toml.display(),
                done.figures,
                done.tables,
                done.files,
                done.metric_sources
            );
            if let Some(sync_report) = done.sync {
                println!("Sync completed ({} item(s)).", sync_report.actions.len());
            } else {
                println!("Next: cd {} && paperlink sync", done.paper_dir.display());
            }
            Ok(())
        }
        SelectOutcome::Cancelled => {
            println!("Cancelled. sync.toml was not modified.");
            Ok(())
        }
    }
}

fn print_init_report(report: &InitReport) {
    println!("Initialized manuscript at {}", report.paper_dir.display());
    println!("  local link: {}", report.local_config.display());
    if let Some(ws) = &report.workspace_file {
        println!("  workspace:  {}", ws.display());
    }
    for file in &report.created_files {
        println!("  created:    {file}");
    }
    for file in &report.skipped_files {
        println!("  kept:       {file}");
    }
    println!("Next: cd {} && paperlink sync", report.paper_dir.display());
    println!(
        "Tip:  run `paperlink select` inside the manuscript folder to pick files interactively."
    );
}

fn print_json<T: serde::Serialize>(value: &T) -> paperlink::Result<()> {
    let json = serde_json::to_string_pretty(value).map_err(|e| PaperlinkError::Json {
        message: e.to_string(),
    })?;
    println!("{json}");
    Ok(())
}
