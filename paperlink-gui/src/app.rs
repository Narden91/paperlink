//! `eframe`/`egui` desktop UI for `paperlink-gui`.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Vec2};
use paperlink::cli::SyncArgs;
use paperlink::config::CODE_DIR_ENV_VAR;
use paperlink::discover::{CandidateArtifact, MAX_DISCOVERED_FILES, default_dest_for_source};
use paperlink::git::{GitMetadata, inspect_git};
use paperlink::manifest::ArtifactCategory;

use crate::actions::{
    CategoryFilter, CreateForm, CreatePreview, LogLevel, LogLine, ManageForm, ManuscriptOverview,
    ScanResult, TaskResult, TemplateChoice, execute_create, execute_link, execute_save_selection,
    execute_scan, execute_status, execute_sync, execute_verify, load_template_choices,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Create,
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickerTarget {
    CreateCode,
    CreateParent,
    ManagePaper,
    ManageRelinkCode,
}

enum WorkerMessage {
    FolderPicked {
        target: PickerTarget,
        path: Option<PathBuf>,
    },
    ScanFinished(Result<ScanResult, String>),
    TaskFinished(TaskResult),
}

#[derive(Default)]
struct ArtifactSelectorState {
    scanned_paper_dir: Option<PathBuf>,
    scanned_code_dir: Option<PathBuf>,
    items: Vec<CandidateArtifact>,
    preserved_globs: Vec<(ArtifactCategory, String, String)>,
    preserved_csv_tables: Vec<String>,
    truncated: bool,
    dirty: bool,
    filter: String,
    category: CategoryFilter,
    include_all: bool,
    error: Option<String>,
}

impl ArtifactSelectorState {
    fn reset(&mut self) {
        self.scanned_paper_dir = None;
        self.scanned_code_dir = None;
        self.items.clear();
        self.preserved_globs.clear();
        self.preserved_csv_tables.clear();
        self.truncated = false;
        self.dirty = false;
        self.error = None;
    }

    fn is_loaded(&self) -> bool {
        self.scanned_paper_dir.is_some()
    }
}

/// Top-level `eframe::App` state.
pub struct PaperlinkApp {
    tab: ActiveTab,
    dark_mode: bool,
    templates: Vec<TemplateChoice>,
    create_form: CreateForm,
    create_preview: CreatePreview,
    cached_git_code_dir: Option<PathBuf>,
    cached_git: Option<GitMetadata>,
    git_rx: Option<Receiver<(PathBuf, Option<GitMetadata>)>>,
    manage_form: ManageForm,
    manage_overview: ManuscriptOverview,
    selector: ArtifactSelectorState,
    busy_label: Option<String>,
    last_result: Option<TaskResult>,
    rx: Option<Receiver<WorkerMessage>>,
}

impl PaperlinkApp {
    #[must_use]
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let dark_mode = false;
        apply_visuals(&cc.egui_ctx, dark_mode);

        let templates = load_template_choices(None);
        let mut create_form = CreateForm::default();
        if !templates
            .iter()
            .any(|t| t.name == create_form.selected_template)
        {
            if let Some(first) = templates.first() {
                create_form.selected_template.clone_from(&first.name);
            }
        }
        let (create_preview, _) = create_form.preview_with_git(None);
        let manage_form = ManageForm::default();
        let manage_overview = manage_form.inspect();

        Self {
            tab: ActiveTab::Create,
            dark_mode,
            templates,
            create_form,
            create_preview,
            cached_git_code_dir: None,
            cached_git: None,
            git_rx: None,
            manage_form,
            manage_overview,
            selector: ArtifactSelectorState::default(),
            busy_label: None,
            last_result: None,
            rx: None,
        }
    }

    fn is_busy(&self) -> bool {
        self.busy_label.is_some()
    }

    /// Switch active tab and color mode (used by deterministic screenshot capture).
    pub fn set_appearance(&mut self, ctx: &egui::Context, tab: ActiveTab, dark_mode: bool) {
        self.tab = tab;
        self.dark_mode = dark_mode;
        apply_visuals(ctx, dark_mode);
    }

    /// Populate Create tab form & preview directly for deterministic documentation screenshots.
    pub fn load_create_preview_state(&mut self, form: CreateForm, preview: CreatePreview) {
        self.create_form = form;
        self.create_preview = preview;
        self.git_rx = None;
        self.last_result = None;
    }

    /// Populate Manage tab form, overview, and log output directly for documentation screenshots.
    pub fn load_manage_preview_state(
        &mut self,
        form: ManageForm,
        overview: ManuscriptOverview,
        result: Option<TaskResult>,
    ) {
        self.manage_form = form;
        self.manage_overview = overview;
        self.selector.reset();
        self.last_result = result;
    }

    /// Populate the Select Artifacts card directly for deterministic documentation screenshots.
    pub fn load_selector_preview_state(
        &mut self,
        paper_dir: PathBuf,
        code_dir: PathBuf,
        items: Vec<CandidateArtifact>,
        preserved_globs: Vec<(ArtifactCategory, String, String)>,
        preserved_csv_tables: Vec<String>,
        dirty: bool,
    ) {
        self.selector.scanned_paper_dir = Some(paper_dir);
        self.selector.scanned_code_dir = Some(code_dir);
        self.selector.items = items;
        self.selector.preserved_globs = preserved_globs;
        self.selector.preserved_csv_tables = preserved_csv_tables;
        self.selector.truncated = false;
        self.selector.dirty = dirty;
        self.selector.filter.clear();
        self.selector.category = CategoryFilter::All;
        self.selector.error = None;
    }

    fn refresh_create_preview(&mut self, ctx: &egui::Context) {
        let (mut preview, canonical_code) = self.create_form.preview_with_git(None);
        if canonical_code == self.cached_git_code_dir {
            preview.code_git.clone_from(&self.cached_git);
        } else {
            self.cached_git_code_dir.clone_from(&canonical_code);
            self.cached_git = None;
            self.git_rx = None;
            if let Some(canon) = canonical_code {
                let (tx, rx) = mpsc::channel();
                let ctx_clone = ctx.clone();
                self.git_rx = Some(rx);
                thread::spawn(move || {
                    let git = inspect_git(&canon).ok().flatten();
                    let _ = tx.send((canon, git));
                    ctx_clone.request_repaint();
                });
            }
        }
        self.create_preview = preview;
    }

    fn refresh_manage_overview(&mut self) {
        self.manage_overview = self.manage_form.inspect();
    }

    fn poll_git_probe(&mut self) {
        let result = {
            let Some(ref rx) = self.git_rx else {
                return;
            };
            match rx.try_recv() {
                Ok(res) => Some(res),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            }
        };
        self.git_rx = None;
        if let Some((canon, git)) = result {
            if self.cached_git_code_dir.as_ref() == Some(&canon) {
                self.cached_git.clone_from(&git);
                self.create_preview.code_git = git;
            }
        }
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        self.poll_git_probe();
        let msg = {
            let Some(ref rx) = self.rx else {
                return;
            };
            match rx.try_recv() {
                Ok(msg) => msg,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.busy_label = None;
                    self.rx = None;
                    self.last_result = Some(TaskResult {
                        ok: false,
                        headline: "Background operation interrupted".to_owned(),
                        lines: vec![LogLine::error(
                            "Background worker exited unexpectedly before reporting a result.",
                        )],
                        created_paper_dir: None,
                    });
                    return;
                }
            }
        };
        self.busy_label = None;
        self.rx = None;

        match msg {
            WorkerMessage::FolderPicked { target, path } => {
                if let Some(picked) = path {
                    let s = picked.to_string_lossy().into_owned();
                    match target {
                        PickerTarget::CreateCode => {
                            self.create_form.code_dir = s;
                            self.create_form.sync_defaults_from_code_dir();
                            self.refresh_create_preview(ctx);
                        }
                        PickerTarget::CreateParent => {
                            self.create_form.parent_dir = s;
                            self.create_form.parent_dir_custom = true;
                            self.refresh_create_preview(ctx);
                        }
                        PickerTarget::ManagePaper => {
                            self.manage_form.paper_dir = s;
                            self.selector.reset();
                            self.refresh_manage_overview();
                        }
                        PickerTarget::ManageRelinkCode => {
                            let paper = PathBuf::from(self.manage_form.paper_dir.trim());
                            let cwd = current_dir_fallback();
                            self.selector.reset();
                            self.spawn_task(ctx, "Updating link...", move || {
                                execute_link(paper, picked, &cwd)
                            });
                        }
                    }
                }
            }
            WorkerMessage::ScanFinished(scan_res) => match scan_res {
                Ok(scan) => {
                    self.selector.scanned_paper_dir = Some(scan.paper_dir);
                    self.selector.scanned_code_dir = Some(scan.code_dir);
                    self.selector.items = scan.discovery.items;
                    self.selector.preserved_globs = scan.discovery.preserved_globs;
                    self.selector.preserved_csv_tables = scan.discovery.preserved_csv_tables;
                    self.selector.truncated = scan.discovery.truncated;
                    self.selector.dirty = false;
                    self.selector.error = None;
                }
                Err(err) => {
                    self.selector.reset();
                    self.selector.error = Some(err);
                }
            },
            WorkerMessage::TaskFinished(result) => {
                if result.ok {
                    self.selector.dirty = false;
                }
                self.last_result = Some(result);
                self.cached_git_code_dir = None;
                self.refresh_create_preview(ctx);
                self.refresh_manage_overview();
            }
        }
    }

    fn trigger_scan(&mut self, ctx: &egui::Context) {
        if self.is_busy() || !self.manage_overview.valid_manuscript {
            return;
        }
        let paper = PathBuf::from(self.manage_form.paper_dir.trim());
        let cwd = current_dir_fallback();
        let env_code = std::env::var(CODE_DIR_ENV_VAR).ok();
        let include_all = self.selector.include_all;

        let (tx, rx) = mpsc::channel();
        let ctx_clone = ctx.clone();
        self.busy_label = Some("Scanning codebase...".to_owned());
        self.rx = Some(rx);
        self.selector.error = None;

        thread::spawn(move || {
            let res = execute_scan(paper, &cwd, env_code.as_deref(), include_all);
            let _ = tx.send(WorkerMessage::ScanFinished(res));
            ctx_clone.request_repaint();
        });
    }

    fn pick_folder(&mut self, ctx: &egui::Context, target: PickerTarget, title: &'static str) {
        if self.is_busy() {
            return;
        }
        let initial_dir = match target {
            PickerTarget::CreateCode => existing_dir_or_none(&self.create_form.code_dir),
            PickerTarget::CreateParent => existing_dir_or_none(&self.create_form.parent_dir),
            PickerTarget::ManagePaper | PickerTarget::ManageRelinkCode => {
                existing_dir_or_none(&self.manage_form.paper_dir)
            }
        };
        let (tx, rx) = mpsc::channel();
        let ctx_clone = ctx.clone();
        self.busy_label = Some(format!("{title}..."));
        self.rx = Some(rx);

        thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(title);
            if let Some(start) = initial_dir {
                dialog = dialog.set_directory(start);
            }
            let picked = dialog.pick_folder();
            let _ = tx.send(WorkerMessage::FolderPicked {
                target,
                path: picked,
            });
            ctx_clone.request_repaint();
        });
    }

    fn spawn_task<F>(&mut self, ctx: &egui::Context, label: &str, job: F)
    where
        F: FnOnce() -> TaskResult + Send + 'static,
    {
        if self.is_busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx_clone = ctx.clone();
        self.busy_label = Some(label.to_owned());
        self.rx = Some(rx);

        thread::spawn(move || {
            let res = job();
            let _ = tx.send(WorkerMessage::TaskFinished(res));
            ctx_clone.request_repaint();
        });
    }

    fn render_top_bar(&mut self, ctx: &egui::Context) {
        let palette = Palette::for_mode(self.dark_mode);
        egui::TopBottomPanel::top("top_bar")
            .frame(
                Frame::new()
                    .fill(palette.surface)
                    .inner_margin(Margin::symmetric(20, 14))
                    .stroke(Stroke::new(1.0, palette.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("paperlink")
                            .size(20.0)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.label(
                        RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                            .size(11.5)
                            .color(palette.text_muted),
                    );

                    ui.add_space(18.0);
                    if tab_pill(
                        ui,
                        &palette,
                        self.tab == ActiveTab::Create,
                        "Create Manuscript",
                    )
                    .clicked()
                    {
                        self.tab = ActiveTab::Create;
                    }
                    if tab_pill(
                        ui,
                        &palette,
                        self.tab == ActiveTab::Manage,
                        "Manage Manuscript",
                    )
                    .clicked()
                    {
                        self.tab = ActiveTab::Manage;
                        self.refresh_manage_overview();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_label = if self.dark_mode { "Light" } else { "Dark" };
                        if ui.button(theme_label).clicked() {
                            self.dark_mode = !self.dark_mode;
                            apply_visuals(ctx, self.dark_mode);
                        }
                        if let Some(ref label) = self.busy_label {
                            ui.spinner();
                            ui.label(RichText::new(label).size(12.0).color(palette.text_muted));
                        }
                    });
                });
            });
    }

    fn render_create_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = Palette::for_mode(self.dark_mode);
        let mut form_changed = false;

        form_changed |= self.render_codebase_card(ui, ctx, &palette);
        ui.add_space(12.0);
        form_changed |= self.render_destination_card(ui, ctx, &palette);
        ui.add_space(12.0);
        form_changed |= self.render_template_card(ui, &palette);

        if form_changed {
            self.refresh_create_preview(ctx);
        }

        self.render_create_validation_messages(ui, &palette);
        ui.add_space(12.0);
        self.render_create_actions(ui, ctx, &palette);
    }

    fn render_codebase_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        palette: &Palette,
    ) -> bool {
        let mut changed = false;
        let busy = self.is_busy();
        let mut pick_code = false;
        section_card(ui, palette, "1. Research Codebase (read-only)", |ui| {
            ui.label(
                RichText::new("paperlink never writes files or Git metadata inside this folder.")
                    .size(12.0)
                    .color(palette.text_muted),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let edit = ui.add_sized(
                    [(ui.available_width() - 96.0).max(80.0), 28.0],
                    egui::TextEdit::singleline(&mut self.create_form.code_dir)
                        .hint_text("Select or paste path to your research codebase..."),
                );
                if edit.changed() {
                    self.create_form.sync_defaults_from_code_dir();
                    changed = true;
                }
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new("Browse...").min_size(Vec2::new(86.0, 28.0)),
                    )
                    .clicked()
                {
                    pick_code = true;
                }
            });

            if self.create_preview.code_dir_valid {
                ui.add_space(4.0);
                let git_note = if self.git_rx.is_some() {
                    "Checking Git status...".to_owned()
                } else if let Some(ref g) = self.create_preview.code_git {
                    format!(
                        "Git repo ({}, {})",
                        g.branch.as_deref().unwrap_or("HEAD"),
                        if g.dirty { "dirty" } else { "clean" }
                    )
                } else {
                    "Not a Git repository".to_owned()
                };
                ui.label(
                    RichText::new(format!("Valid codebase directory — {git_note}"))
                        .size(12.0)
                        .color(palette.success),
                );
            }
        });
        if pick_code {
            self.pick_folder(
                ctx,
                PickerTarget::CreateCode,
                "Select Research Codebase Folder",
            );
        }
        changed
    }

    fn render_destination_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        palette: &Palette,
    ) -> bool {
        let mut changed = false;
        let busy = self.is_busy();
        let mut pick_parent = false;
        section_card(ui, palette, "2. Manuscript Destination", |ui| {
            ui.label(
                RichText::new("Choose the folder where the new manuscript folder will be created.")
                    .size(12.0)
                    .color(palette.text_muted),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let edit = ui.add_sized(
                    [(ui.available_width() - 96.0).max(80.0), 28.0],
                    egui::TextEdit::singleline(&mut self.create_form.parent_dir)
                        .hint_text("Parent folder for the manuscript directory..."),
                );
                if edit.changed() {
                    self.create_form.parent_dir_custom = true;
                    changed = true;
                }
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new("Browse...").min_size(Vec2::new(86.0, 28.0)),
                    )
                    .clicked()
                {
                    pick_parent = true;
                }
            });

            ui.add_space(8.0);
            ui.columns(2, |cols| {
                cols[0].label(
                    RichText::new("Study name")
                        .size(12.0)
                        .color(palette.text_muted),
                );
                let name_edit = cols[0].add_sized(
                    [(cols[0].available_width() - 8.0).max(80.0), 26.0],
                    egui::TextEdit::singleline(&mut self.create_form.study_name)
                        .hint_text("e.g. my-study"),
                );
                if name_edit.changed() {
                    self.create_form.study_name_custom = true;
                    self.create_form.sync_folder_from_study_name();
                    changed = true;
                }

                cols[1].label(
                    RichText::new("Manuscript folder name")
                        .size(12.0)
                        .color(palette.text_muted),
                );
                let folder_edit = cols[1].add_sized(
                    [cols[1].available_width().max(80.0), 26.0],
                    egui::TextEdit::singleline(&mut self.create_form.folder_name)
                        .hint_text("e.g. my-study-paper"),
                );
                if folder_edit.changed() {
                    self.create_form.folder_name_custom = true;
                    changed = true;
                }
            });

            if let Some(ref target) = self.create_preview.target_paper_dir {
                ui.add_space(8.0);
                Frame::new()
                    .fill(palette.subtle_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        let target_disp = display_clean_path(target);
                        let local_disp = display_clean_path(&target.join(".paperlink.local.toml"));
                        ui.label(
                            RichText::new(format!("Manuscript:  {target_disp}"))
                                .monospace()
                                .size(12.0),
                        );
                        ui.label(
                            RichText::new(format!("Local link:  {local_disp}"))
                                .monospace()
                                .size(12.0)
                                .color(palette.text_muted),
                        );
                        if let Some(ref ws) = self.create_preview.workspace_file {
                            ui.label(
                                RichText::new(format!("Workspace:   {}", display_clean_path(ws)))
                                    .monospace()
                                    .size(12.0)
                                    .color(palette.text_muted),
                            );
                        }
                    });
            }
        });
        if pick_parent {
            self.pick_folder(ctx, PickerTarget::CreateParent, "Select Destination Folder");
        }
        changed
    }

    fn render_template_card(&mut self, ui: &mut egui::Ui, palette: &Palette) -> bool {
        let mut changed = false;
        section_card(ui, palette, "3. Manuscript Template", |ui| {
            ui.horizontal_wrapped(|ui| {
                for tpl in &self.templates {
                    let selected = self.create_form.selected_template == tpl.name;
                    let label = format!("{}  ({})", tpl.name, tpl.source.as_str());
                    if tab_pill(ui, palette, selected, &label).clicked() {
                        self.create_form.selected_template.clone_from(&tpl.name);
                        changed = true;
                    }
                }
                if ui.small_button("Refresh").clicked() {
                    self.templates = load_template_choices(None);
                }
            });

            if let Some(active) = self
                .templates
                .iter()
                .find(|t| t.name == self.create_form.selected_template)
            {
                if !active.files.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Files: {}", active.files.join(", ")))
                            .size(11.5)
                            .color(palette.text_muted),
                    );
                }
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .checkbox(&mut self.create_form.init_git, "Initialize Git repo")
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(
                        &mut self.create_form.create_workspace,
                        "Create .code-workspace",
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.checkbox(&mut self.create_form.run_initial_sync, "Run initial sync");
                if ui
                    .checkbox(
                        &mut self.create_form.force,
                        "Allow non-empty folder (--force)",
                    )
                    .changed()
                {
                    changed = true;
                }
            });
        });
        changed
    }

    fn render_create_validation_messages(&self, ui: &mut egui::Ui, palette: &Palette) {
        if self.create_preview.errors.is_empty() && self.create_preview.warnings.is_empty() {
            return;
        }
        ui.add_space(8.0);
        for err in &self.create_preview.errors {
            ui.label(
                RichText::new(format!("• {err}"))
                    .size(12.0)
                    .color(palette.error),
            );
        }
        for warn in &self.create_preview.warnings {
            ui.label(
                RichText::new(format!("• {warn}"))
                    .size(12.0)
                    .color(palette.warn),
            );
        }
    }

    fn render_create_actions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, palette: &Palette) {
        ui.horizontal(|ui| {
            let can_create = !self.is_busy() && self.create_preview.is_ready();
            let create_btn = egui::Button::new(
                RichText::new("Create Manuscript")
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(if can_create {
                palette.accent
            } else {
                palette.disabled_bg
            })
            .min_size(Vec2::new(165.0, 34.0));

            if ui.add_enabled(can_create, create_btn).clicked() {
                if let Some(init_args) = self
                    .create_form
                    .to_init_args_from_preview(&self.create_preview)
                {
                    let run_initial_sync = self.create_form.run_initial_sync;
                    let cwd = current_dir_fallback();
                    self.spawn_task(ctx, "Creating manuscript...", move || {
                        execute_create(&init_args, run_initial_sync, &cwd)
                    });
                }
            }

            if ui
                .add_enabled(
                    !self.is_busy(),
                    egui::Button::new("Reset").min_size(Vec2::new(72.0, 34.0)),
                )
                .clicked()
            {
                let selected_template = self.create_form.selected_template.clone();
                self.create_form = CreateForm {
                    selected_template,
                    ..Default::default()
                };
                self.refresh_create_preview(ctx);
                self.last_result = None;
            }
        });
    }

    fn render_manage_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = Palette::for_mode(self.dark_mode);
        self.render_manage_repo_card(ui, ctx, &palette);
        ui.add_space(12.0);
        self.render_manage_actions_card(ui, ctx, &palette);
        ui.add_space(12.0);
        self.render_artifact_selector_card(ui, ctx, &palette);
    }

    fn render_manage_repo_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        palette: &Palette,
    ) {
        let mut dir_changed = false;
        let busy = self.is_busy();
        let mut pick_paper = false;

        section_card(ui, palette, "Manuscript Repository", |ui| {
            ui.horizontal(|ui| {
                let edit = ui.add_sized(
                    [(ui.available_width() - 96.0).max(80.0), 28.0],
                    egui::TextEdit::singleline(&mut self.manage_form.paper_dir)
                        .hint_text("Select an existing manuscript folder containing sync.toml..."),
                );
                if edit.changed() {
                    dir_changed = true;
                }
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new("Browse...").min_size(Vec2::new(86.0, 28.0)),
                    )
                    .clicked()
                {
                    pick_paper = true;
                }
            });

            if dir_changed {
                self.selector.reset();
                self.refresh_manage_overview();
            }

            ui.add_space(6.0);
            if self.manage_overview.valid_manuscript {
                let linked = self
                    .manage_overview
                    .linked_code_dir
                    .as_deref()
                    .unwrap_or("(not linked — click Link Codebase)");
                ui.label(
                    RichText::new(format!(
                        "Target: {}  |  Output: {}  |  Rules: {} fig, {} tab, {} file, {} metric source(s)",
                        self.manage_overview.target.as_deref().unwrap_or("?"),
                        self.manage_overview.output_dir.as_deref().unwrap_or("generated"),
                        self.manage_overview.figures_count,
                        self.manage_overview.tables_count,
                        self.manage_overview.files_count,
                        self.manage_overview.metric_sources_count,
                    ))
                    .size(12.0)
                    .color(palette.success),
                );
                ui.label(
                    RichText::new(format!("Linked codebase: {linked}"))
                        .monospace()
                        .size(12.0)
                        .color(palette.text_muted),
                );
                if let Some(ref err) = self.manage_overview.error {
                    ui.label(RichText::new(err).size(12.0).color(palette.error));
                }
            } else if let Some(ref err) = self.manage_overview.error {
                ui.label(RichText::new(err).size(12.0).color(palette.error));
            } else {
                ui.label(
                    RichText::new(
                        "Pick any manuscript repository with sync.toml to run Link, Sync, Status, or Verify.",
                    )
                    .size(12.0)
                    .color(palette.text_muted),
                );
            }
        });

        if pick_paper {
            self.pick_folder(ctx, PickerTarget::ManagePaper, "Select Manuscript Folder");
        }
    }

    fn render_manage_actions_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        palette: &Palette,
    ) {
        let enabled = !self.is_busy() && self.manage_overview.valid_manuscript;
        let paper_path = PathBuf::from(self.manage_form.paper_dir.trim());
        let mut start_sync = false;
        let mut start_status = false;
        let mut start_verify = false;
        let mut pick_relink = false;

        section_card(ui, palette, "Actions", |ui| {
            ui.horizontal_wrapped(|ui| {
                let sync_btn =
                    egui::Button::new(RichText::new("Sync").strong().color(Color32::WHITE))
                        .fill(if enabled {
                            palette.accent
                        } else {
                            palette.disabled_bg
                        })
                        .min_size(Vec2::new(92.0, 32.0));

                if ui.add_enabled(enabled, sync_btn).clicked() {
                    start_sync = true;
                }
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new("Status").min_size(Vec2::new(90.0, 32.0)),
                    )
                    .clicked()
                {
                    start_status = true;
                }
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new("Verify").min_size(Vec2::new(90.0, 32.0)),
                    )
                    .clicked()
                {
                    start_verify = true;
                }
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new("Link Codebase...").min_size(Vec2::new(125.0, 32.0)),
                    )
                    .clicked()
                {
                    pick_relink = true;
                }
            });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut self.manage_form.sync_strict,
                    "Sync --strict (clean Git)",
                );
                ui.checkbox(&mut self.manage_form.sync_dry_run, "Sync --dry-run");
                ui.checkbox(&mut self.manage_form.sync_no_prune, "Sync --no-prune");
                ui.checkbox(
                    &mut self.manage_form.verify_strict,
                    "Verify --strict (fail on unused)",
                );
            });
        });

        if start_sync {
            let args = SyncArgs {
                paper: Some(paper_path),
                code: None,
                dry_run: self.manage_form.sync_dry_run,
                strict: self.manage_form.sync_strict,
                no_prune: self.manage_form.sync_no_prune,
                json: false,
            };
            let cwd = current_dir_fallback();
            let env_code = std::env::var(CODE_DIR_ENV_VAR).ok();
            self.spawn_task(ctx, "Running sync...", move || {
                execute_sync(&args, &cwd, env_code.as_deref())
            });
        } else if start_status {
            let cwd = current_dir_fallback();
            let env_code = std::env::var(CODE_DIR_ENV_VAR).ok();
            self.spawn_task(ctx, "Checking status...", move || {
                execute_status(paper_path, &cwd, env_code.as_deref())
            });
        } else if start_verify {
            let strict = self.manage_form.verify_strict;
            let cwd = current_dir_fallback();
            self.spawn_task(ctx, "Verifying manuscript...", move || {
                execute_verify(paper_path, strict, &cwd)
            });
        } else if pick_relink {
            self.pick_folder(
                ctx,
                PickerTarget::ManageRelinkCode,
                "Select Local Codebase Checkout",
            );
        }
    }

    fn render_artifact_selector_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        palette: &Palette,
    ) {
        let enabled = !self.is_busy() && self.manage_overview.valid_manuscript;
        let mut request_scan = false;
        let mut request_save: Option<bool> = None;

        section_card(ui, palette, "Select Artifacts (sync.toml)", |ui| {
            ui.horizontal_wrapped(|ui| {
                let scan_label = if self.selector.is_loaded() {
                    "Rescan Codebase"
                } else {
                    "Scan Codebase"
                };
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(scan_label).min_size(Vec2::new(128.0, 28.0)),
                    )
                    .clicked()
                {
                    request_scan = true;
                }
                if ui
                    .checkbox(&mut self.selector.include_all, "Show all files")
                    .changed()
                    && self.selector.is_loaded()
                {
                    request_scan = true;
                }
                if let Some(ref code_dir) = self.selector.scanned_code_dir {
                    ui.label(
                        RichText::new(format!(
                            "{} file(s) found in {}",
                            self.selector.items.len(),
                            display_clean_path(code_dir)
                        ))
                        .size(11.5)
                        .color(palette.text_muted),
                    );
                } else {
                    ui.label(
                        RichText::new(
                            "Scan the linked codebase to check/uncheck figures, tables, files, and metrics visually.",
                        )
                        .size(12.0)
                        .color(palette.text_muted),
                    );
                }
            });

            if let Some(ref err) = self.selector.error {
                ui.add_space(6.0);
                ui.label(RichText::new(err).size(12.0).color(palette.error));
            }

            if !self.selector.is_loaded() {
                return;
            }

            if !self.selector.preserved_globs.is_empty()
                || !self.selector.preserved_csv_tables.is_empty()
            {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "Preserved on save: {} glob rule(s), {} CSV table rule(s).",
                        self.selector.preserved_globs.len(),
                        self.selector.preserved_csv_tables.len()
                    ))
                    .size(11.5)
                    .color(palette.text_muted),
                );
            }
            if self.selector.truncated {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "Scan capped at {MAX_DISCOVERED_FILES} files; edit sync.toml directly for globs or additional files."
                    ))
                    .size(11.5)
                    .color(palette.warn),
                );
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    [210.0, 24.0],
                    egui::TextEdit::singleline(&mut self.selector.filter)
                        .hint_text("Filter path or destination..."),
                );
                for cat_filter in [
                    CategoryFilter::All,
                    CategoryFilter::Figures,
                    CategoryFilter::Tables,
                    CategoryFilter::Metrics,
                    CategoryFilter::Files,
                ] {
                    if tab_pill(
                        ui,
                        palette,
                        self.selector.category == cat_filter,
                        cat_filter.label(),
                    )
                    .clicked()
                    {
                        self.selector.category = cat_filter;
                    }
                }
            });

            let filter_lower = self.selector.filter.trim().to_ascii_lowercase();
            let visible_indices: Vec<usize> = self
                .selector
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    self.selector.category.matches(item.category)
                        && (filter_lower.is_empty()
                            || item.source_rel.to_ascii_lowercase().contains(&filter_lower)
                            || item.dest.to_ascii_lowercase().contains(&filter_lower))
                })
                .map(|(idx, _)| idx)
                .collect();

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.small_button("Select visible").clicked() {
                    for &idx in &visible_indices {
                        self.selector.items[idx].selected = true;
                    }
                    self.selector.dirty = true;
                }
                if ui.small_button("Deselect visible").clicked() {
                    for &idx in &visible_indices {
                        self.selector.items[idx].selected = false;
                    }
                    self.selector.dirty = true;
                }
                ui.label(
                    RichText::new(format!(
                        "Showing {} of {}",
                        visible_indices.len(),
                        self.selector.items.len()
                    ))
                    .size(11.5)
                    .color(palette.text_muted),
                );
            });

            ui.add_space(6.0);
            Frame::new()
                .fill(palette.subtle_bg)
                .corner_radius(CornerRadius::same(6))
                .stroke(Stroke::new(1.0, palette.border))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if visible_indices.is_empty() {
                        ui.label(
                            RichText::new("No matching files in codebase.")
                                .size(12.0)
                                .color(palette.text_muted),
                        );
                        return;
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("artifact_selector_scroll")
                        .max_height(220.0)
                        .show(ui, |ui| {
                            for &idx in &visible_indices {
                                let item = &mut self.selector.items[idx];
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut item.selected, "").changed() {
                                        self.selector.dirty = true;
                                    }

                                    let prev_cat = item.category;
                                    egui::ComboBox::from_id_salt(("selector_cat", idx))
                                        .width(72.0)
                                        .selected_text(category_short_label(item.category))
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut item.category,
                                                ArtifactCategory::Figures,
                                                "Figure",
                                            );
                                            ui.selectable_value(
                                                &mut item.category,
                                                ArtifactCategory::Tables,
                                                "Table",
                                            );
                                            ui.selectable_value(
                                                &mut item.category,
                                                ArtifactCategory::Metrics,
                                                "Metric",
                                            );
                                            ui.selectable_value(
                                                &mut item.category,
                                                ArtifactCategory::Files,
                                                "File",
                                            );
                                        });
                                    if item.category != prev_cat {
                                        if item.category == ArtifactCategory::Metrics {
                                            item.dest.clear();
                                        } else if item.dest.is_empty() {
                                            item.dest = default_dest_for_source(&item.source_rel);
                                        }
                                        self.selector.dirty = true;
                                    }

                                    let path_color = if item.selected {
                                        palette.text_primary
                                    } else {
                                        palette.text_muted
                                    };
                                    ui.label(
                                        RichText::new(&item.source_rel)
                                            .monospace()
                                            .size(12.0)
                                            .color(path_color),
                                    );

                                    if item.category == ArtifactCategory::Metrics {
                                        ui.label(
                                            RichText::new("-> metrics")
                                                .size(11.5)
                                                .color(palette.text_muted),
                                        );
                                    } else if item.selected {
                                        ui.label(
                                            RichText::new("->")
                                                .size(11.5)
                                                .color(palette.text_muted),
                                        );
                                        if ui
                                            .add_sized(
                                                [150.0, 22.0],
                                                egui::TextEdit::singleline(&mut item.dest)
                                                    .hint_text("dest filename"),
                                            )
                                            .changed()
                                        {
                                            self.selector.dirty = true;
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new(format!("-> {}", item.dest))
                                                .monospace()
                                                .size(11.5)
                                                .color(palette.text_muted),
                                        );
                                    }
                                });
                            }
                        });
                });

            ui.add_space(8.0);
            let (mut n_fig, mut n_tab, mut n_met, mut n_file) = (0usize, 0usize, 0usize, 0usize);
            for item in self.selector.items.iter().filter(|i| i.selected) {
                match item.category {
                    ArtifactCategory::Figures => n_fig += 1,
                    ArtifactCategory::Tables => n_tab += 1,
                    ArtifactCategory::Metrics => n_met += 1,
                    ArtifactCategory::Files => n_file += 1,
                }
            }
            let total_sel = n_fig + n_tab + n_met + n_file;
            let dirty_note = if self.selector.dirty {
                "  •  unsaved changes"
            } else {
                ""
            };
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new("Save to sync.toml").min_size(Vec2::new(130.0, 30.0)),
                    )
                    .clicked()
                {
                    request_save = Some(false);
                }

                let save_sync_btn = egui::Button::new(
                    RichText::new("Save & Sync").strong().color(Color32::WHITE),
                )
                .fill(if enabled {
                    palette.accent
                } else {
                    palette.disabled_bg
                })
                .min_size(Vec2::new(115.0, 30.0));
                if ui.add_enabled(enabled, save_sync_btn).clicked() {
                    request_save = Some(true);
                }

                ui.label(
                    RichText::new(format!(
                        "{total_sel} selected ({n_fig} fig, {n_tab} tab, {n_met} metric, {n_file} file){dirty_note}"
                    ))
                    .size(12.0)
                    .color(if self.selector.dirty {
                        palette.warn
                    } else {
                        palette.text_muted
                    }),
                );
            });
        });

        if request_scan {
            self.trigger_scan(ctx);
        } else if let Some(also_sync) = request_save {
            let paper = PathBuf::from(self.manage_form.paper_dir.trim());
            let items = self.selector.items.clone();
            let cwd = current_dir_fallback();
            let env_code = std::env::var(CODE_DIR_ENV_VAR).ok();
            let sync_opts = (
                self.manage_form.sync_strict,
                self.manage_form.sync_dry_run,
                self.manage_form.sync_no_prune,
            );
            let label = if also_sync {
                "Saving sync.toml & syncing..."
            } else {
                "Saving sync.toml..."
            };
            self.spawn_task(ctx, label, move || {
                execute_save_selection(
                    paper,
                    &items,
                    &cwd,
                    env_code.as_deref(),
                    also_sync,
                    sync_opts,
                )
            });
        }
    }

    fn render_output_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = Palette::for_mode(self.dark_mode);
        let mut clear_result = false;
        let mut open_paper: Option<PathBuf> = None;

        if let Some(ref result) = self.last_result {
            ui.add_space(12.0);
            Frame::new()
                .fill(palette.surface)
                .corner_radius(CornerRadius::same(8))
                .stroke(Stroke::new(
                    1.0,
                    if result.ok {
                        palette.success
                    } else {
                        palette.error
                    },
                ))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&result.headline)
                                .strong()
                                .color(if result.ok {
                                    palette.success
                                } else {
                                    palette.error
                                }),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Clear").clicked() {
                                clear_result = true;
                            }
                            if let Some(ref paper) = result.created_paper_dir {
                                if ui.small_button("Open in Manage Tab").clicked() {
                                    open_paper = Some(paper.clone());
                                }
                            }
                        });
                    });

                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for line in &result.lines {
                                let color = match line.level {
                                    LogLevel::Info => palette.text_primary,
                                    LogLevel::Success => palette.success,
                                    LogLevel::Warn => palette.warn,
                                    LogLevel::Error => palette.error,
                                };
                                ui.label(
                                    RichText::new(&line.text)
                                        .monospace()
                                        .size(12.0)
                                        .color(color),
                                );
                            }
                        });
                });
        }

        if clear_result {
            self.last_result = None;
        }
        if let Some(paper) = open_paper {
            self.manage_form.paper_dir = paper.to_string_lossy().into_owned();
            self.selector.reset();
            self.refresh_manage_overview();
            self.tab = ActiveTab::Manage;
            self.trigger_scan(ctx);
        }
    }
}

impl eframe::App for PaperlinkApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker(ctx);
        if self.is_busy() || self.git_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }

        self.render_top_bar(ctx);

        let palette = Palette::for_mode(self.dark_mode);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    match self.tab {
                        ActiveTab::Create => self.render_create_tab(ui, ctx),
                        ActiveTab::Manage => self.render_manage_tab(ui, ctx),
                    }
                    self.render_output_panel(ui, ctx);
                });
            });
    }
}

const fn category_short_label(cat: ArtifactCategory) -> &'static str {
    match cat {
        ArtifactCategory::Figures => "Figure",
        ArtifactCategory::Tables => "Table",
        ArtifactCategory::Metrics => "Metric",
        ArtifactCategory::Files => "File",
    }
}

fn section_card(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    content: impl FnOnce(&mut egui::Ui),
) {
    Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0, palette.border))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .size(14.5)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            content(ui);
        });
}

struct Palette {
    canvas: Color32,
    surface: Color32,
    subtle_bg: Color32,
    border: Color32,
    text_primary: Color32,
    text_muted: Color32,
    accent: Color32,
    disabled_bg: Color32,
    success: Color32,
    warn: Color32,
    error: Color32,
}

impl Palette {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                canvas: Color32::from_rgb(20, 22, 26),
                surface: Color32::from_rgb(29, 32, 38),
                subtle_bg: Color32::from_rgb(23, 25, 30),
                border: Color32::from_rgb(52, 57, 68),
                text_primary: Color32::from_rgb(234, 237, 242),
                text_muted: Color32::from_rgb(154, 163, 178),
                accent: Color32::from_rgb(45, 114, 210),
                disabled_bg: Color32::from_rgb(64, 70, 82),
                success: Color32::from_rgb(76, 195, 138),
                warn: Color32::from_rgb(235, 179, 75),
                error: Color32::from_rgb(238, 108, 108),
            }
        } else {
            Self {
                canvas: Color32::from_rgb(246, 245, 242),
                surface: Color32::from_rgb(255, 255, 255),
                subtle_bg: Color32::from_rgb(248, 247, 244),
                border: Color32::from_rgb(222, 219, 212),
                text_primary: Color32::from_rgb(28, 31, 36),
                text_muted: Color32::from_rgb(104, 110, 120),
                accent: Color32::from_rgb(28, 92, 176),
                disabled_bg: Color32::from_rgb(176, 181, 190),
                success: Color32::from_rgb(24, 121, 78),
                warn: Color32::from_rgb(166, 104, 12),
                error: Color32::from_rgb(186, 45, 45),
            }
        }
    }
}

fn apply_visuals(ctx: &egui::Context, dark: bool) {
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let palette = Palette::for_mode(dark);
    visuals.window_fill = palette.surface;
    visuals.panel_fill = palette.canvas;
    visuals.extreme_bg_color = palette.subtle_bg;
    visuals.selection.bg_fill = palette.accent;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.accent);
    ctx.set_visuals(visuals);
}

fn tab_pill(ui: &mut egui::Ui, palette: &Palette, selected: bool, label: &str) -> egui::Response {
    let text = if selected {
        RichText::new(label).strong().color(Color32::WHITE)
    } else {
        RichText::new(label).color(palette.text_primary)
    };
    let btn = egui::Button::new(text)
        .fill(if selected {
            palette.accent
        } else {
            palette.subtle_bg
        })
        .stroke(Stroke::new(
            1.0,
            if selected {
                palette.accent
            } else {
                palette.border
            },
        ))
        .corner_radius(CornerRadius::same(6));
    ui.add(btn)
}

fn display_clean_path(path: &std::path::Path) -> String {
    let raw = path.to_string_lossy();
    // Preserve Unix-style forward slashes when a path already starts with `/` (e.g. demo paths).
    if raw.starts_with('/') {
        raw.replace('\\', "/")
    } else {
        raw.into_owned()
    }
}

fn existing_dir_or_none(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = PathBuf::from(trimmed);
    if p.is_dir() { Some(p) } else { None }
}

fn current_dir_fallback() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}
