//! `paperlink watch`: debounced filesystem watcher that re-runs `paperlink sync`
//! on changes to `sync.toml` or source directories inside `code_dir`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::cli::{SyncArgs, WatchArgs};
use crate::config::{
    SYNC_TOML, find_paper_root, load_sync_config, resolve_code_dir_from, strip_verbatim_prefix,
};
use crate::error::{PaperlinkError, Result};
use crate::glob_resolve::collect_watch_roots;
use crate::sync::{SyncReport, run_sync};

/// Statistics returned when a watch loop stops cleanly.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchStats {
    /// Total number of sync attempts executed (including the initial sync).
    pub sync_runs: usize,
    /// Number of sync attempts that succeeded.
    pub successful_syncs: usize,
    /// Number of sync attempts that logged an error without exiting the loop.
    pub failed_syncs: usize,
}

/// Run `paperlink watch`, exiting cleanly with `Ok` on `Ctrl-C`.
pub fn run_watch(args: &WatchArgs, cwd: &Path, env_code_dir: Option<&str>) -> Result<WatchStats> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let handler_flag = Arc::clone(&stop_flag);
    ctrlc::set_handler(move || {
        handler_flag.store(true, Ordering::Release);
    })
    .map_err(|e| PaperlinkError::Watch {
        message: format!("failed to install Ctrl-C handler: {e}"),
    })?;

    run_watch_until(args, cwd, env_code_dir, stop_flag)
}

/// Run the debounced watch loop until `stop_flag` becomes `true`.
///
/// Exposed separately so integration tests can test debouncing and clean shutdown
/// without sending OS signals.
pub fn run_watch_until(
    args: &WatchArgs,
    cwd: &Path,
    env_code_dir: Option<&str>,
    stop_flag: Arc<AtomicBool>,
) -> Result<WatchStats> {
    let paper_dir = find_paper_root(args.paper.as_deref(), cwd)?;
    let cfg = load_sync_config(&paper_dir)?;
    let canonical_code =
        resolve_code_dir_from(&paper_dir, cwd, args.code.as_deref(), env_code_dir)?;
    let sync_toml_path = paper_dir.join(SYNC_TOML);

    let sync_args = SyncArgs {
        paper: Some(paper_dir.clone()),
        code: args.code.clone(),
        dry_run: false,
        strict: args.strict,
        no_prune: false,
        json: false,
    };

    // Register watchers before the initial sync so changes made during initial sync are never missed.
    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher: RecommendedWatcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| PaperlinkError::Watch {
        message: e.to_string(),
    })?;

    // Watch `paper_dir` non-recursively so atomic editor saves to `sync.toml` are always observed.
    watcher
        .watch(&paper_dir, RecursiveMode::NonRecursive)
        .map_err(|e| PaperlinkError::Watch {
            message: format!("failed to watch {}: {e}", paper_dir.display()),
        })?;

    let mut watched_roots: BTreeSet<PathBuf> = BTreeSet::new();
    update_watched_roots(&mut watcher, &mut watched_roots, &canonical_code, &cfg)?;

    let mut stats = WatchStats::default();
    execute_logged_sync(&sync_args, cwd, env_code_dir, &mut stats);

    let debounce = Duration::from_millis(args.debounce_ms);
    let poll_slice = Duration::from_millis(50);
    let mut pending_last_event: Option<Instant> = None;
    let mut config_changed = false;

    while !stop_flag.load(Ordering::Acquire) {
        let wait_time = match pending_last_event {
            Some(last) => debounce.saturating_sub(last.elapsed()).min(poll_slice),
            None => poll_slice,
        };

        match rx.recv_timeout(wait_time) {
            Ok(Ok(event)) => {
                if let Some(kind) = classify_watch_event(&event, &sync_toml_path, &canonical_code) {
                    if kind == TriggerKind::Config {
                        config_changed = true;
                    }
                    pending_last_event = Some(Instant::now());
                }
            }
            Ok(Err(err)) => {
                eprintln!("watch error: {err}");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if let Some(last) = pending_last_event {
            if last.elapsed() >= debounce {
                pending_last_event = None;
                if config_changed {
                    config_changed = false;
                    if let Ok(updated_cfg) = load_sync_config(&paper_dir) {
                        if let Err(err) = update_watched_roots(
                            &mut watcher,
                            &mut watched_roots,
                            &canonical_code,
                            &updated_cfg,
                        ) {
                            eprintln!("watch warning: {err}");
                        }
                    }
                }
                execute_logged_sync(&sync_args, cwd, env_code_dir, &mut stats);
            }
        }
    }

    Ok(stats)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TriggerKind {
    Config,
    Code,
}

fn classify_watch_event(
    event: &Event,
    sync_toml_path: &Path,
    canonical_code: &Path,
) -> Option<TriggerKind> {
    if matches!(event.kind, EventKind::Access(_)) {
        return None;
    }

    let norm_sync_toml = strip_verbatim_prefix(sync_toml_path);
    let sync_toml_name = norm_sync_toml.file_name();
    let sync_toml_parent = norm_sync_toml.parent();
    let norm_code = strip_verbatim_prefix(canonical_code);

    for path in &event.paths {
        let norm_path = strip_verbatim_prefix(path);
        if path == sync_toml_path
            || norm_path == norm_sync_toml
            || (norm_path.file_name() == sync_toml_name && norm_path.parent() == sync_toml_parent)
        {
            return Some(TriggerKind::Config);
        }
        // Check both verbatim and stripped paths so Windows/Unix event paths match reliably.
        if path.starts_with(canonical_code) || norm_path.starts_with(&norm_code) {
            // Ignore `.git` metadata churn inside `code_dir`.
            if !path.components().any(|c| c.as_os_str() == ".git") {
                return Some(TriggerKind::Code);
            }
        }
    }

    None
}

fn update_watched_roots(
    watcher: &mut RecommendedWatcher,
    watched_roots: &mut BTreeSet<PathBuf>,
    canonical_code: &Path,
    cfg: &crate::config::SyncConfig,
) -> Result<()> {
    let desired: BTreeSet<PathBuf> = collect_watch_roots(canonical_code, cfg)
        .into_iter()
        .collect();

    let stale: Vec<PathBuf> = watched_roots.difference(&desired).cloned().collect();
    for old in stale {
        let _ = watcher.unwatch(&old);
        watched_roots.remove(&old);
    }

    for root in &desired {
        if !watched_roots.contains(root) {
            watcher
                .watch(root, RecursiveMode::Recursive)
                .map_err(|e| PaperlinkError::Watch {
                    message: format!("failed to watch {}: {e}", root.display()),
                })?;
            watched_roots.insert(root.clone());
        }
    }
    Ok(())
}

fn execute_logged_sync(
    sync_args: &SyncArgs,
    cwd: &Path,
    env_code_dir: Option<&str>,
    stats: &mut WatchStats,
) {
    stats.sync_runs += 1;
    match run_sync(sync_args, cwd, env_code_dir) {
        Ok(report) => {
            stats.successful_syncs += 1;
            print_watch_sync_summary(&report);
        }
        Err(err) => {
            stats.failed_syncs += 1;
            eprintln!("watch sync error: {err}");
        }
    }
}

fn print_watch_sync_summary(report: &SyncReport) {
    let mut created = 0usize;
    let mut updated = 0usize;
    let mut pruned = 0usize;
    for item in &report.actions {
        match item.action {
            crate::sync::SyncActionKind::Create => created += 1,
            crate::sync::SyncActionKind::Update => updated += 1,
            crate::sync::SyncActionKind::Prune => pruned += 1,
            crate::sync::SyncActionKind::Unchanged => {}
        }
    }
    println!("synced: {created} created, {updated} updated, {pruned} pruned");
}
