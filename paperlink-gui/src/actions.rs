//! Pure state, validation, path previews, and background command runners for `paperlink-gui`.

use std::fs;
use std::path::{Path, PathBuf};

use paperlink::cli::{InitArgs, LinkArgs, StatusArgs, SyncArgs, VerifyArgs};
use paperlink::config::{
    default_study_name, ensure_outside_code_dir, find_paper_root, is_valid_single_dir_name,
    load_local_config, load_sync_config, resolve_code_dir_from, strip_verbatim_prefix,
};
use paperlink::discover::{
    CandidateArtifact, DiscoveryResult, apply_selection_to_config, discover_codebase_candidates,
    save_sync_config,
};
use paperlink::git::{GitMetadata, inspect_git};
use paperlink::init::{run_init, run_link, sanitize_workspace_slug};
use paperlink::manifest::ArtifactCategory;
use paperlink::status::compute_status;
use paperlink::sync::run_sync;
use paperlink::templates::{TemplateSource, list_templates, resolve_template};
use paperlink::verify::compute_verify;

/// Severity level for a line shown in the GUI output log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

/// One formatted line in the desktop output panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub level: LogLevel,
    pub text: String,
}

impl LogLine {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            level: LogLevel::Info,
            text: text.into(),
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self {
            level: LogLevel::Success,
            text: text.into(),
        }
    }

    pub fn warn(text: impl Into<String>) -> Self {
        Self {
            level: LogLevel::Warn,
            text: text.into(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            level: LogLevel::Error,
            text: text.into(),
        }
    }
}

/// Result returned from a background task thread.
#[derive(Debug, Clone)]
pub struct TaskResult {
    pub ok: bool,
    pub headline: String,
    pub lines: Vec<LogLine>,
    /// Newly created manuscript directory when `Create` succeeds.
    pub created_paper_dir: Option<PathBuf>,
}

/// Category filter for the GUI assisted `sync.toml` selector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CategoryFilter {
    #[default]
    All,
    Figures,
    Tables,
    Metrics,
    Files,
}

impl CategoryFilter {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Figures => "Figures",
            Self::Tables => "Tables",
            Self::Metrics => "Metrics",
            Self::Files => "Files",
        }
    }

    #[must_use]
    pub const fn matches(self, cat: ArtifactCategory) -> bool {
        match self {
            Self::All => true,
            Self::Figures => matches!(cat, ArtifactCategory::Figures),
            Self::Tables => matches!(cat, ArtifactCategory::Tables),
            Self::Metrics => matches!(cat, ArtifactCategory::Metrics),
            Self::Files => matches!(cat, ArtifactCategory::Files),
        }
    }
}

/// Result returned from scanning `code_dir` on a background thread.
#[derive(Debug, Clone)]
pub struct ScanResult {
    pub paper_dir: PathBuf,
    pub code_dir: PathBuf,
    pub discovery: DiscoveryResult,
}

/// Scan the linked codebase read-only and merge with current `sync.toml` selections.
pub fn execute_scan(
    paper_dir: PathBuf,
    cwd: &Path,
    env_code_dir: Option<&str>,
    include_all: bool,
) -> Result<ScanResult, String> {
    let root = find_paper_root(Some(&paper_dir), cwd).map_err(|e| e.to_string())?;
    let cfg = load_sync_config(&root).map_err(|e| e.to_string())?;
    let canonical_code =
        resolve_code_dir_from(&root, cwd, None, env_code_dir).map_err(|e| e.to_string())?;
    let discovery = discover_codebase_candidates(&canonical_code, &cfg, include_all)
        .map_err(|e| e.to_string())?;
    Ok(ScanResult {
        paper_dir: root,
        code_dir: strip_verbatim_prefix(&canonical_code),
        discovery,
    })
}

/// Save assisted artifact selections to `sync.toml` and optionally run `paperlink sync`.
#[must_use]
pub fn execute_save_selection(
    paper_dir: PathBuf,
    items: &[CandidateArtifact],
    cwd: &Path,
    env_code_dir: Option<&str>,
    also_sync: bool,
    sync_opts: (bool, bool, bool),
) -> TaskResult {
    let save_res = (|| -> paperlink::Result<(PathBuf, usize, usize, usize, usize)> {
        let root = find_paper_root(Some(&paper_dir), cwd)?;
        let cfg = load_sync_config(&root)?;
        let canonical_code = resolve_code_dir_from(&root, cwd, None, env_code_dir)?;
        let updated = apply_selection_to_config(&cfg, items)?;
        let saved = save_sync_config(&root, &canonical_code, &updated)?;
        Ok((
            saved,
            updated.figures.len(),
            updated.tables.len(),
            updated.files.len(),
            updated.metrics.sources.len(),
        ))
    })();

    let (saved_path, figs, tabs, files, metrics) = match save_res {
        Ok(ok) => ok,
        Err(err) => {
            return TaskResult {
                ok: false,
                headline: "Failed to save sync.toml".to_owned(),
                lines: vec![LogLine::error(err.to_string())],
                created_paper_dir: None,
            };
        }
    };

    let mut lines = vec![LogLine::success(format!(
        "Saved {} ({figs} figure(s), {tabs} table(s), {files} file(s), {metrics} metric source(s)).",
        saved_path.display()
    ))];

    if !also_sync {
        return TaskResult {
            ok: true,
            headline: "Saved sync.toml".to_owned(),
            lines,
            created_paper_dir: None,
        };
    }

    let (strict, dry_run, no_prune) = sync_opts;
    let sync_args = SyncArgs {
        paper: Some(paper_dir),
        code: None,
        dry_run,
        strict,
        no_prune,
        json: false,
    };
    let sync_res = execute_sync(&sync_args, cwd, env_code_dir);
    lines.extend(sync_res.lines);
    TaskResult {
        ok: sync_res.ok,
        headline: if sync_res.ok {
            format!("Saved sync.toml & {}", sync_res.headline)
        } else {
            format!("Saved sync.toml, but {}", sync_res.headline)
        },
        lines,
        created_paper_dir: None,
    }
}

/// Template metadata cached for the template selector UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateChoice {
    pub name: String,
    pub source: TemplateSource,
    pub files: Vec<String>,
}

/// Load available built-in and user templates with their file lists.
pub fn load_template_choices(config_dir_override: Option<&Path>) -> Vec<TemplateChoice> {
    let Ok(listed) = list_templates(config_dir_override) else {
        return Vec::new();
    };
    listed
        .into_iter()
        .map(|(name, source)| {
            let files = resolve_template(&name, config_dir_override)
                .map(|t| t.files.into_iter().map(|f| f.rel_path).collect())
                .unwrap_or_default();
            TemplateChoice {
                name,
                source,
                files,
            }
        })
        .collect()
}

/// Form state for the "Create Manuscript" tab.
#[derive(Debug, Clone)]
pub struct CreateForm {
    pub code_dir: String,
    pub parent_dir: String,
    pub parent_dir_custom: bool,
    pub study_name: String,
    pub study_name_custom: bool,
    pub folder_name: String,
    pub folder_name_custom: bool,
    pub selected_template: String,
    pub init_git: bool,
    pub create_workspace: bool,
    pub force: bool,
    pub run_initial_sync: bool,
}

impl Default for CreateForm {
    fn default() -> Self {
        Self {
            code_dir: String::new(),
            parent_dir: String::new(),
            parent_dir_custom: false,
            study_name: String::new(),
            study_name_custom: false,
            folder_name: String::new(),
            folder_name_custom: false,
            selected_template: "latex-article".to_owned(),
            init_git: true,
            create_workspace: true,
            force: false,
            run_initial_sync: true,
        }
    }
}

/// Live preview & validation computed from [`CreateForm`].
#[derive(Debug, Clone)]
pub struct CreatePreview {
    pub code_dir_valid: bool,
    pub code_git: Option<GitMetadata>,
    pub target_paper_dir: Option<PathBuf>,
    pub workspace_file: Option<PathBuf>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl CreatePreview {
    pub fn is_ready(&self) -> bool {
        self.code_dir_valid && self.target_paper_dir.is_some() && self.errors.is_empty()
    }
}

impl CreateForm {
    /// Update auto-derived fields after `code_dir` changes.
    pub fn sync_defaults_from_code_dir(&mut self) {
        let trimmed = self.code_dir.trim();
        if trimmed.is_empty() {
            return;
        }
        let path = Path::new(trimmed);
        let clean = fs::canonicalize(path)
            .map(|p| strip_verbatim_prefix(&p))
            .unwrap_or_else(|_| path.to_path_buf());

        if !self.parent_dir_custom {
            if let Some(parent) = clean.parent() {
                if !parent.as_os_str().is_empty() {
                    self.parent_dir = parent.to_string_lossy().into_owned();
                }
            }
        }

        if !self.study_name_custom {
            self.study_name = default_study_name(&clean);
        }

        if !self.folder_name_custom && !self.study_name.trim().is_empty() {
            self.folder_name = format!("{}-paper", self.study_name.trim());
        }
    }

    /// Keep `folder_name` aligned with `study_name` until customized.
    pub fn sync_folder_from_study_name(&mut self) {
        if !self.folder_name_custom {
            let slug = self.study_name.trim();
            if !slug.is_empty() {
                self.folder_name = format!("{slug}-paper");
            }
        }
    }

    /// Validate fields and preview the exact paths `paperlink init` will create,
    /// including synchronous Git inspection (intended for tests and one-shot checks).
    #[must_use]
    pub fn preview(&self) -> CreatePreview {
        let (mut preview, canonical_code) = self.preview_with_git(None);
        if let Some(canon) = canonical_code {
            preview.code_git = inspect_git(&canon).ok().flatten();
        }
        preview
    }

    /// Validate fields and preview paths using pre-fetched `code_git` without spawning
    /// any `git` subprocesses on the UI thread. Also returns the canonical `code_dir`.
    #[must_use]
    pub fn preview_with_git(
        &self,
        cached_git: Option<GitMetadata>,
    ) -> (CreatePreview, Option<PathBuf>) {
        let mut errors = Vec::new();
        let mut warnings = Vec::new();

        let code_trimmed = self.code_dir.trim();
        let code_path = Path::new(code_trimmed);
        let mut code_dir_valid = false;
        let mut canonical_code: Option<PathBuf> = None;
        let mut code_git = None;

        if code_trimmed.is_empty() {
            errors.push("Select an existing research codebase folder.".to_owned());
        } else if !code_path.is_dir() {
            errors.push(format!("Codebase folder not found: {code_trimmed}"));
        } else if let Ok(canon) = fs::canonicalize(code_path) {
            code_dir_valid = true;
            code_git = cached_git;
            canonical_code = Some(canon);
        } else {
            errors.push(format!("Cannot access codebase folder: {code_trimmed}"));
        }

        let parent_trimmed = self.parent_dir.trim();
        let folder_trimmed = self.folder_name.trim();
        let study_trimmed = self.study_name.trim();

        if parent_trimmed.is_empty() {
            errors.push(
                "Select a destination folder where the manuscript folder will be created."
                    .to_owned(),
            );
        }
        let folder_valid = if folder_trimmed.is_empty() {
            errors.push("Enter a manuscript folder name.".to_owned());
            false
        } else if !is_valid_single_dir_name(folder_trimmed) {
            errors.push(
                "Manuscript folder name must be a single folder name without slashes or drive prefixes."
                    .to_owned(),
            );
            false
        } else {
            true
        };
        if study_trimmed.is_empty() {
            errors.push("Enter a study name.".to_owned());
        }
        if self.selected_template.trim().is_empty() {
            errors.push("Select a manuscript template.".to_owned());
        }

        let target_paper_dir = if !parent_trimmed.is_empty() && folder_valid {
            let raw_target = Path::new(parent_trimmed).join(folder_trimmed);
            if let Some(ref canon_code) = canonical_code {
                match ensure_outside_code_dir(canon_code, &raw_target) {
                    Ok(safe) => {
                        if safe.exists() {
                            if !safe.is_dir() {
                                errors.push(format!(
                                    "Target path already exists as a file: {}",
                                    safe.display()
                                ));
                            } else if fs::read_dir(&safe)
                                .ok()
                                .and_then(|mut it| it.next())
                                .is_some()
                            {
                                if self.force {
                                    warnings.push(
                                        "Target folder is non-empty; existing main.tex, main.typ, and sync.toml will be preserved."
                                            .to_owned(),
                                    );
                                } else {
                                    errors.push(
                                        "Target folder is not empty. Choose another name or enable --force."
                                            .to_owned(),
                                    );
                                }
                            }
                        }
                        Some(safe)
                    }
                    Err(_) => {
                        errors.push(
                            "Manuscript folder must be outside the research codebase folder."
                                .to_owned(),
                        );
                        None
                    }
                }
            } else {
                Some(raw_target)
            }
        } else {
            None
        };

        let workspace_file = if self.create_workspace {
            canonical_code.as_ref().and_then(|canon_code| {
                let clean_code = strip_verbatim_prefix(canon_code);
                let parent_of_code = clean_code.parent()?;
                let safe_slug = sanitize_workspace_slug(study_trimmed);
                let ws_candidate = parent_of_code.join(format!("{safe_slug}.code-workspace"));
                ensure_outside_code_dir(canon_code, &ws_candidate).ok()
            })
        } else {
            None
        };

        (
            CreatePreview {
                code_dir_valid,
                code_git,
                target_paper_dir,
                workspace_file,
                errors,
                warnings,
            },
            canonical_code,
        )
    }

    /// Build [`InitArgs`] from an already-validated [`CreatePreview`] without re-running I/O.
    #[must_use]
    pub fn to_init_args_from_preview(&self, preview: &CreatePreview) -> Option<InitArgs> {
        if !preview.is_ready() {
            return None;
        }
        Some(InitArgs {
            code_dir: PathBuf::from(self.code_dir.trim()),
            paper: preview.target_paper_dir.clone(),
            template: self.selected_template.clone(),
            name: Some(self.study_name.trim().to_owned()),
            no_git: !self.init_git,
            no_workspace: !self.create_workspace,
            force: self.force,
            interactive: false,
        })
    }

    /// Build [`InitArgs`] when the form is valid.
    #[must_use]
    pub fn to_init_args(&self) -> Option<InitArgs> {
        let preview = self.preview();
        self.to_init_args_from_preview(&preview)
    }
}

/// Form state for the "Manage Manuscript" tab.
#[derive(Debug, Clone, Default)]
pub struct ManageForm {
    pub paper_dir: String,
    pub sync_strict: bool,
    pub sync_dry_run: bool,
    pub sync_no_prune: bool,
    pub verify_strict: bool,
}

/// Read-only inspection summary of an existing manuscript directory.
#[derive(Debug, Clone, Default)]
pub struct ManuscriptOverview {
    pub valid_manuscript: bool,
    pub target: Option<String>,
    pub output_dir: Option<String>,
    pub linked_code_dir: Option<String>,
    pub figures_count: usize,
    pub tables_count: usize,
    pub files_count: usize,
    pub metric_sources_count: usize,
    pub error: Option<String>,
}

impl ManageForm {
    /// Inspect `sync.toml` and `.paperlink.local.toml` for the selected manuscript folder.
    pub fn inspect(&self) -> ManuscriptOverview {
        let trimmed = self.paper_dir.trim();
        if trimmed.is_empty() {
            return ManuscriptOverview::default();
        }
        let dir = Path::new(trimmed);
        if !dir.is_dir() {
            return ManuscriptOverview {
                error: Some(format!("Folder not found: {trimmed}")),
                ..Default::default()
            };
        }
        match load_sync_config(dir) {
            Ok(cfg) => {
                let (linked_code_dir, local_error) = match load_local_config(dir) {
                    Ok(local) => (local.map(|l| l.code_dir), None),
                    Err(err) => (None, Some(format!("Invalid .paperlink.local.toml: {err}"))),
                };
                let target = match cfg.output.target {
                    paperlink::config::OutputTarget::Latex => "latex",
                    paperlink::config::OutputTarget::Typst => "typst",
                    paperlink::config::OutputTarget::Both => "both",
                };
                ManuscriptOverview {
                    valid_manuscript: true,
                    target: Some(target.to_owned()),
                    output_dir: Some(cfg.output.dir.to_string_lossy().into_owned()),
                    linked_code_dir,
                    figures_count: cfg.figures.len(),
                    tables_count: cfg.tables.len(),
                    files_count: cfg.files.len(),
                    metric_sources_count: cfg.metrics.sources.len() + cfg.metrics.csv_tables.len(),
                    error: local_error,
                }
            }
            Err(err) => ManuscriptOverview {
                error: Some(err.to_string()),
                ..Default::default()
            },
        }
    }
}

/// Run `paperlink init` (and optional initial `paperlink sync`) for the GUI worker thread.
pub fn execute_create(init_args: &InitArgs, run_initial_sync: bool, cwd: &Path) -> TaskResult {
    match run_init(init_args, None) {
        Ok(report) => {
            let mut lines = vec![
                LogLine::success(format!(
                    "Created manuscript at {}",
                    report.paper_dir.display()
                )),
                LogLine::info(format!("Local link: {}", report.local_config.display())),
            ];
            if let Some(ws) = &report.workspace_file {
                lines.push(LogLine::info(format!(
                    "VS Code workspace: {}",
                    ws.display()
                )));
            }
            if report.git_initialized {
                lines.push(LogLine::info(
                    "Initialized Git repository in manuscript folder.",
                ));
            }
            for file in &report.created_files {
                lines.push(LogLine::info(format!("  created: {file}")));
            }
            for file in &report.skipped_files {
                lines.push(LogLine::warn(format!("  kept existing: {file}")));
            }

            let mut initial_sync_failed = false;
            if run_initial_sync {
                let sync_args = SyncArgs {
                    paper: Some(report.paper_dir.clone()),
                    code: None,
                    dry_run: false,
                    strict: false,
                    no_prune: false,
                    json: false,
                };
                match run_sync(&sync_args, cwd, None) {
                    Ok(sync_rep) => {
                        lines.push(LogLine::success(format!(
                            "Initial sync completed ({} item(s)).",
                            sync_rep.actions.len()
                        )));
                        for act in &sync_rep.actions {
                            lines.push(LogLine::info(format!(
                                "  {:<9} {}",
                                act.action.as_str(),
                                act.dest
                            )));
                        }
                    }
                    Err(err) => {
                        initial_sync_failed = true;
                        lines.push(LogLine::warn(format!("Initial sync skipped/failed: {err}")));
                    }
                }
            }

            let headline = if initial_sync_failed {
                format!(
                    "Manuscript created at {} (initial sync failed)",
                    report.paper_dir.display()
                )
            } else {
                format!("Manuscript ready at {}", report.paper_dir.display())
            };

            TaskResult {
                ok: true,
                headline,
                lines,
                created_paper_dir: Some(report.paper_dir),
            }
        }
        Err(err) => TaskResult {
            ok: false,
            headline: "Failed to create manuscript".to_owned(),
            lines: vec![LogLine::error(err.to_string())],
            created_paper_dir: None,
        },
    }
}

/// Run `paperlink link` for the GUI worker thread.
pub fn execute_link(paper_dir: PathBuf, code_dir: PathBuf, cwd: &Path) -> TaskResult {
    let args = LinkArgs {
        code_dir,
        paper: Some(paper_dir),
    };
    match run_link(&args, cwd) {
        Ok(report) => {
            let mut lines = vec![LogLine::success(format!(
                "Linked {} -> {}",
                report.paper_dir.display(),
                report.stored_code_dir
            ))];
            if !report.gitignore_has_local_config {
                lines.push(LogLine::warn(
                    ".gitignore does not list .paperlink.local.toml",
                ));
            }
            TaskResult {
                ok: true,
                headline: "Codebase link updated".to_owned(),
                lines,
                created_paper_dir: None,
            }
        }
        Err(err) => TaskResult {
            ok: false,
            headline: "Link failed".to_owned(),
            lines: vec![LogLine::error(err.to_string())],
            created_paper_dir: None,
        },
    }
}

/// Run `paperlink sync` for the GUI worker thread.
pub fn execute_sync(args: &SyncArgs, cwd: &Path, env_code_dir: Option<&str>) -> TaskResult {
    match run_sync(args, cwd, env_code_dir) {
        Ok(report) => {
            let mut lines = Vec::new();
            if report.dry_run {
                lines.push(LogLine::warn("Dry run: no files were modified on disk."));
            }
            for item in &report.actions {
                let text = match &item.source {
                    Some(src) if !src.is_empty() => {
                        format!("{:<9} {} <- {src}", item.action.as_str(), item.dest)
                    }
                    _ => format!("{:<9} {}", item.action.as_str(), item.dest),
                };
                let level = match item.action {
                    paperlink::sync::SyncActionKind::Create
                    | paperlink::sync::SyncActionKind::Update => LogLevel::Success,
                    paperlink::sync::SyncActionKind::Prune => LogLevel::Warn,
                    paperlink::sync::SyncActionKind::Unchanged => LogLevel::Info,
                };
                lines.push(LogLine { level, text });
            }
            if lines.is_empty() {
                lines.push(LogLine::info("No artifacts declared in sync.toml."));
            }
            TaskResult {
                ok: true,
                headline: if report.dry_run {
                    "Dry-run sync complete".to_owned()
                } else {
                    "Sync complete".to_owned()
                },
                lines,
                created_paper_dir: None,
            }
        }
        Err(err) => TaskResult {
            ok: false,
            headline: "Sync failed".to_owned(),
            lines: vec![LogLine::error(err.to_string())],
            created_paper_dir: None,
        },
    }
}

/// Run `paperlink status` for the GUI worker thread.
pub fn execute_status(paper_dir: PathBuf, cwd: &Path, env_code_dir: Option<&str>) -> TaskResult {
    let args = StatusArgs {
        paper: Some(paper_dir),
        code: None,
        check: false,
        json: false,
    };
    match compute_status(&args, cwd, env_code_dir) {
        Ok(report) => {
            let mut lines = Vec::new();
            if report.git.drifted {
                lines.push(LogLine::warn("GIT       DRIFTED"));
            } else {
                lines.push(LogLine::success("GIT       UP_TO_DATE"));
            }
            if !report.manifest_present {
                lines.push(LogLine::warn("MANIFEST  MISSING (run Sync first)"));
            }
            for item in &report.items {
                let level = if item.state.is_drift() {
                    LogLevel::Warn
                } else {
                    LogLevel::Success
                };
                lines.push(LogLine {
                    level,
                    text: format!(
                        "{:<19} {} <- {}",
                        item.state.as_str(),
                        item.dest,
                        item.source
                    ),
                });
            }
            TaskResult {
                ok: !report.has_drift,
                headline: if report.has_drift {
                    "Drift detected".to_owned()
                } else {
                    "Manuscript is up to date".to_owned()
                },
                lines,
                created_paper_dir: None,
            }
        }
        Err(err) => TaskResult {
            ok: false,
            headline: "Status check failed".to_owned(),
            lines: vec![LogLine::error(err.to_string())],
            created_paper_dir: None,
        },
    }
}

/// Run `paperlink verify` for the GUI worker thread.
pub fn execute_verify(paper_dir: PathBuf, strict: bool, cwd: &Path) -> TaskResult {
    let args = VerifyArgs {
        paper: Some(paper_dir),
        strict,
        json: false,
    };
    match compute_verify(&args, cwd) {
        Ok(report) => {
            let mut lines = Vec::new();
            if !report.manifest_present {
                lines.push(LogLine::error("MANIFEST.json is missing"));
            }
            for missing in &report.missing_manifest_files {
                lines.push(LogLine::error(format!("MISSING {missing}")));
            }
            for tampered in &report.tampered_files {
                lines.push(LogLine::error(format!(
                    "TAMPER  {} (expected {}, found {})",
                    tampered.dest, tampered.expected_sha256, tampered.actual_sha256
                )));
            }
            for m in &report.missing_macro_keys {
                lines.push(LogLine::error(format!(
                    "KEY     {}:{}: undefined key `{}`",
                    m.file, m.line, m.target
                )));
            }
            for a in &report.missing_artifact_refs {
                lines.push(LogLine::error(format!(
                    "ASSET   {}:{}: missing artifact `{}`",
                    a.file, a.line, a.target
                )));
            }
            for k in &report.unused_keys {
                lines.push(LogLine::warn(format!("UNUSED  key `{k}`")));
            }
            for f in &report.unused_artifacts {
                lines.push(LogLine::warn(format!("UNUSED  file `{f}`")));
            }
            if report.ok {
                lines.push(LogLine::success("Manuscript verification passed."));
            }
            TaskResult {
                ok: report.ok,
                headline: if report.ok {
                    "Verification passed".to_owned()
                } else {
                    "Verification failed".to_owned()
                },
                lines,
                created_paper_dir: None,
            }
        }
        Err(err) => TaskResult {
            ok: false,
            headline: "Verify failed".to_owned(),
            lines: vec![LogLine::error(err.to_string())],
            created_paper_dir: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn create_form_autofills_and_validates_paths() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("genomics-study");
        fs::create_dir_all(&code).unwrap();

        let mut form = CreateForm {
            code_dir: code.to_string_lossy().into_owned(),
            ..Default::default()
        };
        form.sync_defaults_from_code_dir();

        assert_eq!(form.study_name, "genomics-study");
        assert_eq!(form.folder_name, "genomics-study-paper");
        let preview = form.preview();
        assert!(preview.is_ready(), "errors: {:?}", preview.errors);

        // Workspace preview must match `run_init` slug sanitization for spaces and dots.
        form.study_name = "Cardiac Study 2026".to_owned();
        form.study_name_custom = true;
        let ws_preview = form.preview().workspace_file.unwrap();
        assert_eq!(
            ws_preview.file_name().and_then(|n| n.to_str()),
            Some("Cardiac-Study-2026.code-workspace")
        );
        form.study_name = "...".to_owned();
        let dot_ws_preview = form.preview().workspace_file.unwrap();
        assert_eq!(
            dot_ws_preview.file_name().and_then(|n| n.to_str()),
            Some("study.code-workspace")
        );

        // Placing manuscript inside code_dir must be rejected in preview.
        form.parent_dir = code.to_string_lossy().into_owned();
        form.parent_dir_custom = true;
        let bad_preview = form.preview();
        assert!(!bad_preview.is_ready());
        assert!(bad_preview.errors.iter().any(|e| e.contains("outside")));

        // Drive-prefixed folder names must be rejected so Path::join cannot escape parent_dir.
        form.parent_dir = root.path().to_string_lossy().into_owned();
        form.folder_name = "C:escape".to_owned();
        let (drive_preview, _) = form.preview_with_git(None);
        assert!(!drive_preview.is_ready());
        assert!(
            drive_preview
                .errors
                .iter()
                .any(|e| e.contains("drive prefixes"))
        );
    }

    #[test]
    fn manage_inspect_surfaces_malformed_local_config_error() {
        let root = TempDir::new().unwrap();
        fs::write(root.path().join("sync.toml"), "schema_version = 1\n").unwrap();
        fs::write(root.path().join(".paperlink.local.toml"), "not = [valid\n").unwrap();

        let manage = ManageForm {
            paper_dir: root.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let overview = manage.inspect();
        assert!(overview.valid_manuscript);
        assert!(overview.linked_code_dir.is_none());
        assert!(
            overview
                .error
                .as_deref()
                .is_some_and(|e| e.contains(".paperlink.local.toml"))
        );
    }

    #[test]
    fn execute_create_and_manage_round_trip() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("ml-study");
        let dest_parent = root.path().join("papers");
        fs::create_dir_all(&code).unwrap();
        fs::create_dir_all(&dest_parent).unwrap();

        let mut form = CreateForm {
            code_dir: code.to_string_lossy().into_owned(),
            ..Default::default()
        };
        form.sync_defaults_from_code_dir();
        form.parent_dir = dest_parent.to_string_lossy().into_owned();
        form.parent_dir_custom = true;
        form.selected_template = "typst-article".to_owned();
        form.init_git = false;
        form.create_workspace = false;

        let init_args = form.to_init_args().unwrap();
        let created = execute_create(&init_args, true, root.path());
        assert!(created.ok, "{:?}", created.lines);
        let paper_dir = created.created_paper_dir.unwrap();
        assert!(paper_dir.join("main.typ").is_file());
        assert!(paper_dir.join("generated/MANIFEST.json").is_file());

        let manage = ManageForm {
            paper_dir: paper_dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let overview = manage.inspect();
        assert!(overview.valid_manuscript);
        assert_eq!(overview.target.as_deref(), Some("typst"));

        let status = execute_status(paper_dir.clone(), root.path(), None);
        assert!(status.ok, "{:?}", status.lines);

        let verify = execute_verify(paper_dir, true, root.path());
        assert!(verify.ok, "{:?}", verify.lines);
    }

    #[test]
    fn scan_toggle_save_and_sync_round_trip() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("bio-study");
        let dest_parent = root.path().join("papers");
        fs::create_dir_all(code.join("outputs")).unwrap();
        fs::create_dir_all(&dest_parent).unwrap();
        fs::write(code.join("outputs/roc.pdf"), b"%PDF-roc").unwrap();
        fs::write(code.join("outputs/metrics.json"), r#"{"auroc": 0.93}"#).unwrap();

        let mut form = CreateForm {
            code_dir: code.to_string_lossy().into_owned(),
            ..Default::default()
        };
        form.sync_defaults_from_code_dir();
        form.parent_dir = dest_parent.to_string_lossy().into_owned();
        form.parent_dir_custom = true;
        form.init_git = false;
        form.create_workspace = false;

        let created = execute_create(&form.to_init_args().unwrap(), false, root.path());
        assert!(created.ok, "{:?}", created.lines);
        let paper_dir = created.created_paper_dir.unwrap();

        let mut scanned = execute_scan(paper_dir.clone(), root.path(), None, false).unwrap();
        assert_eq!(scanned.discovery.items.len(), 2);
        for item in &mut scanned.discovery.items {
            item.selected = true;
        }

        let res = execute_save_selection(
            paper_dir.clone(),
            &scanned.discovery.items,
            root.path(),
            None,
            true,
            (false, false, false),
        );
        assert!(res.ok, "{:?}", res.lines);
        assert!(paper_dir.join("generated/figures/roc.pdf").is_file());
        let tex = fs::read_to_string(paper_dir.join("generated/results.tex")).unwrap();
        assert!(tex.contains(r"\defres{auroc}{0.93}"));
    }
}
