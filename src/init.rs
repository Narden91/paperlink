//! `paperlink init` and `paperlink link` command implementations.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::cli::{InitArgs, LinkArgs};
use crate::config::{
    LOCAL_CONFIG_TOML, compute_relative_or_absolute, default_study_name, ensure_outside_code_dir,
    find_paper_root, strip_verbatim_prefix, validate_dest_within, write_local_config,
};
use crate::error::{PaperlinkError, Result};
use crate::git::git_init;
use crate::hash::atomic_write_bytes;
use crate::templates::{resolve_template, substitute_study_name};

/// Protected author files never overwritten by `paperlink init --force`.
const PROTECTED_INIT_FILES: &[&str] = &["main.tex", "main.typ", "sync.toml"];

/// Summary returned by [`run_init`].
#[derive(Debug, Clone)]
pub struct InitReport {
    /// Manuscript directory that was created or initialized.
    pub paper_dir: PathBuf,
    /// Path to `.paperlink.local.toml`.
    pub local_config: PathBuf,
    /// Path to `<name>.code-workspace` if created.
    pub workspace_file: Option<PathBuf>,
    /// Template files written (relative paths).
    pub created_files: Vec<String>,
    /// Protected files preserved under `--force`.
    pub skipped_files: Vec<String>,
    /// Whether `git init` was run inside `paper_dir`.
    pub git_initialized: bool,
}

/// Summary returned by [`run_link`].
#[derive(Debug, Clone)]
pub struct LinkReport {
    /// Manuscript root directory.
    pub paper_dir: PathBuf,
    /// Written `.paperlink.local.toml` path.
    pub local_config: PathBuf,
    /// Value stored for `code_dir` inside `.paperlink.local.toml`.
    pub stored_code_dir: String,
    /// `true` if `.gitignore` lists `.paperlink.local.toml`.
    pub gitignore_has_local_config: bool,
}

#[derive(Serialize)]
struct WorkspaceFile {
    folders: Vec<WorkspaceFolder>,
    settings: serde_json::Map<String, serde_json::Value>,
}

#[derive(Serialize)]
struct WorkspaceFolder {
    name: String,
    path: String,
}

/// Execute `paperlink init`, creating a sibling manuscript repository without
/// writing anything inside `code_dir`.
pub fn run_init(args: &InitArgs, config_dir_override: Option<&Path>) -> Result<InitReport> {
    if !args.code_dir.is_dir() {
        return Err(PaperlinkError::CodeDirNotFound {
            path: args.code_dir.clone(),
        });
    }

    let canonical_code =
        fs::canonicalize(&args.code_dir).map_err(|e| PaperlinkError::io(&args.code_dir, e))?;
    let clean_code = strip_verbatim_prefix(&canonical_code);

    let code_dir_name = default_study_name(&clean_code);

    let parent_of_code = clean_code
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let study_name = args.name.clone().unwrap_or_else(|| code_dir_name.clone());

    let paper_dir = match &args.paper {
        Some(custom) => custom.clone(),
        None => parent_of_code.join(format!("{code_dir_name}-paper")),
    };

    // Resolve template first so an invalid template never leaves partial directories behind.
    let template = resolve_template(&args.template, config_dir_override)?;

    // Ensure `paper_dir` does not reside inside `code_dir` (Invariant 1: zero writes in `code_dir`)
    // and obtain a normalized `..`-free path before creating any directories.
    let paper_dir = ensure_outside_code_dir(&canonical_code, &paper_dir)?;

    if paper_dir.exists() {
        if !paper_dir.is_dir() {
            return Err(PaperlinkError::Io {
                path: Some(paper_dir),
                source: std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "target path exists and is not a directory",
                ),
            });
        }
        let is_non_empty = fs::read_dir(&paper_dir)
            .map_err(|e| PaperlinkError::io(&paper_dir, e))?
            .next()
            .is_some();
        if is_non_empty && !args.force {
            return Err(PaperlinkError::TargetDirNotEmpty { path: paper_dir });
        }
    } else {
        fs::create_dir_all(&paper_dir).map_err(|e| PaperlinkError::io(&paper_dir, e))?;
    }

    let canonical_paper =
        fs::canonicalize(&paper_dir).map_err(|e| PaperlinkError::io(&paper_dir, e))?;
    if canonical_paper.starts_with(&canonical_code) {
        return Err(PaperlinkError::PathTraversal {
            path: paper_dir,
            reason: "manuscript directory must not be inside code_dir".to_owned(),
        });
    }
    let clean_paper = strip_verbatim_prefix(&canonical_paper);

    // Validate all template destinations and local config before writing any files
    // so `--force` into an existing directory with symlinks cannot escape `paper_dir` or enter `code_dir`.
    for file in &template.files {
        validate_dest_within(&canonical_paper, &canonical_code, Path::new(&file.rel_path))?;
    }
    validate_dest_within(
        &canonical_paper,
        &canonical_code,
        Path::new(LOCAL_CONFIG_TOML),
    )?;

    let mut created_files = Vec::new();
    let mut skipped_files = Vec::new();

    for file in &template.files {
        let dest = clean_paper.join(&file.rel_path);
        if args.force && PROTECTED_INIT_FILES.contains(&file.rel_path.as_str()) && dest.exists() {
            skipped_files.push(file.rel_path.clone());
            continue;
        }
        let rendered = substitute_study_name(&file.bytes, &study_name);
        atomic_write_bytes(&dest, &rendered)?;
        created_files.push(file.rel_path.clone());
    }

    let stored_code_dir = compute_relative_or_absolute(&clean_paper, &clean_code);
    let local_config = write_local_config(&clean_paper, &stored_code_dir)?;

    let git_initialized = if !args.no_git && !clean_paper.join(".git").exists() {
        git_init(&clean_paper)?;
        true
    } else {
        false
    };

    let workspace_file = if args.no_workspace {
        None
    } else {
        let safe_slug = sanitize_workspace_slug(&study_name);
        let ws_path = ensure_outside_code_dir(
            &canonical_code,
            &parent_of_code.join(format!("{safe_slug}.code-workspace")),
        )?;

        let ws = WorkspaceFile {
            folders: vec![
                WorkspaceFolder {
                    name: "code".to_owned(),
                    path: compute_relative_or_absolute(&parent_of_code, &clean_code),
                },
                WorkspaceFolder {
                    name: "paper".to_owned(),
                    path: compute_relative_or_absolute(&parent_of_code, &clean_paper),
                },
            ],
            settings: serde_json::Map::new(),
        };
        let mut json = serde_json::to_string_pretty(&ws).map_err(|e| PaperlinkError::Json {
            message: e.to_string(),
        })?;
        json = json.replace("\r\n", "\n");
        if !json.ends_with('\n') {
            json.push('\n');
        }
        atomic_write_bytes(&ws_path, json.as_bytes())?;
        Some(ws_path)
    };

    Ok(InitReport {
        paper_dir: clean_paper,
        local_config,
        workspace_file,
        created_files,
        skipped_files,
        git_initialized,
    })
}

/// Execute `paperlink link`, updating `.paperlink.local.toml` in an existing manuscript repo.
pub fn run_link(args: &LinkArgs, cwd: &Path) -> Result<LinkReport> {
    let paper_dir = find_paper_root(args.paper.as_deref(), cwd)?;
    let canonical_paper =
        fs::canonicalize(&paper_dir).map_err(|e| PaperlinkError::io(&paper_dir, e))?;

    let raw_code = if args.code_dir.is_absolute() {
        args.code_dir.clone()
    } else {
        cwd.join(&args.code_dir)
    };
    if !raw_code.is_dir() {
        return Err(PaperlinkError::CodeDirNotFound { path: raw_code });
    }
    let canonical_code =
        fs::canonicalize(&raw_code).map_err(|e| PaperlinkError::io(&raw_code, e))?;
    let _ = ensure_outside_code_dir(&canonical_code, &paper_dir)?;
    validate_dest_within(
        &canonical_paper,
        &canonical_code,
        Path::new(LOCAL_CONFIG_TOML),
    )?;
    let clean_code = strip_verbatim_prefix(&canonical_code);

    let stored_code_dir = compute_relative_or_absolute(&paper_dir, &clean_code);
    let local_config = write_local_config(&paper_dir, &stored_code_dir)?;
    let gitignore_has_local_config = check_gitignore_lists_local(&paper_dir);

    Ok(LinkReport {
        paper_dir,
        local_config,
        stored_code_dir,
        gitignore_has_local_config,
    })
}

fn check_gitignore_lists_local(paper_dir: &Path) -> bool {
    let path = paper_dir.join(".gitignore");
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    raw.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == ".paperlink.local.toml" || trimmed == "/.paperlink.local.toml"
    })
}

/// Sanitize a study name into a safe single-segment filename stem for `<slug>.code-workspace`.
#[must_use]
pub fn sanitize_workspace_slug(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        "study".to_owned()
    } else {
        trimmed.to_owned()
    }
}
