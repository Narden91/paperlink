#![forbid(unsafe_code)]

//! Captures Light (Create tab) and Dark (Select Artifacts + Manage Sync) screenshots of
//! `paperlink-gui` directly from the `egui` framebuffer into `docs/screenshots/`.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use paperlink::discover::CandidateArtifact;
use paperlink::git::GitMetadata;
use paperlink::manifest::ArtifactCategory;
use paperlink_gui::actions::{
    CreateForm, CreatePreview, LogLine, ManageForm, ManuscriptOverview, TaskResult,
};
use paperlink_gui::app::{ActiveTab, PaperlinkApp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureStage {
    RenderCreateLight(u8),
    WaitCreateLight,
    RenderSelectDark(u8),
    WaitSelectDark,
    RenderManageDark(u8),
    WaitManageDark,
    Done,
}

struct CaptureHarness {
    app: PaperlinkApp,
    stage: CaptureStage,
    out_dir: PathBuf,
}

impl CaptureHarness {
    fn new(cc: &eframe::CreationContext<'_>, out_dir: PathBuf) -> Self {
        let mut app = PaperlinkApp::new(cc);
        apply_create_scene(&mut app, &cc.egui_ctx);
        Self {
            app,
            stage: CaptureStage::RenderCreateLight(0),
            out_dir,
        }
    }
}

impl eframe::App for CaptureHarness {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.update(ctx, frame);

        let captured: Option<Arc<egui::ColorImage>> = ctx.input(|i| {
            i.events.iter().find_map(|ev| {
                if let egui::Event::Screenshot { image, .. } = ev {
                    Some(Arc::clone(image))
                } else {
                    None
                }
            })
        });

        match self.stage {
            CaptureStage::RenderCreateLight(n) => {
                if n >= 4 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::UserData::default(),
                    ));
                    self.stage = CaptureStage::WaitCreateLight;
                } else {
                    self.stage = CaptureStage::RenderCreateLight(n + 1);
                }
                ctx.request_repaint();
            }
            CaptureStage::WaitCreateLight => {
                if let Some(img) = captured {
                    save_color_image(&self.out_dir.join("gui-create-light.png"), &img);
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        780.0, 680.0,
                    )));
                    apply_select_scene(&mut self.app, ctx);
                    self.stage = CaptureStage::RenderSelectDark(0);
                }
                ctx.request_repaint();
            }
            CaptureStage::RenderSelectDark(n) => {
                if n >= 4 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::UserData::default(),
                    ));
                    self.stage = CaptureStage::WaitSelectDark;
                } else {
                    self.stage = CaptureStage::RenderSelectDark(n + 1);
                }
                ctx.request_repaint();
            }
            CaptureStage::WaitSelectDark => {
                if let Some(img) = captured {
                    save_color_image(&self.out_dir.join("gui-select-dark.png"), &img);
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        780.0, 650.0,
                    )));
                    apply_manage_scene(&mut self.app, ctx);
                    self.stage = CaptureStage::RenderManageDark(0);
                }
                ctx.request_repaint();
            }
            CaptureStage::RenderManageDark(n) => {
                if n >= 4 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::UserData::default(),
                    ));
                    self.stage = CaptureStage::WaitManageDark;
                } else {
                    self.stage = CaptureStage::RenderManageDark(n + 1);
                }
                ctx.request_repaint();
            }
            CaptureStage::WaitManageDark => {
                if let Some(img) = captured {
                    save_color_image(&self.out_dir.join("gui-manage-dark.png"), &img);
                    self.stage = CaptureStage::Done;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                ctx.request_repaint();
            }
            CaptureStage::Done => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn apply_create_scene(app: &mut PaperlinkApp, ctx: &egui::Context) {
    app.set_appearance(ctx, ActiveTab::Create, false);
    let form = CreateForm {
        code_dir: "/workspace/cardiac-ml".to_owned(),
        parent_dir: "/workspace".to_owned(),
        parent_dir_custom: true,
        study_name: "cardiac-ml".to_owned(),
        study_name_custom: true,
        folder_name: "cardiac-ml-paper".to_owned(),
        folder_name_custom: true,
        selected_template: "latex-article".to_owned(),
        init_git: true,
        create_workspace: true,
        force: false,
        run_initial_sync: true,
    };
    let preview = CreatePreview {
        code_dir_valid: true,
        code_git: Some(GitMetadata {
            commit: Some("a1b2c3d4e5f6789012345678901234567890abcd".to_owned()),
            branch: Some("main".to_owned()),
            dirty: false,
            remote_url: Some("https://github.com/lab/cardiac-ml.git".to_owned()),
        }),
        target_paper_dir: Some(PathBuf::from("/workspace/cardiac-ml-paper")),
        workspace_file: Some(PathBuf::from("/workspace/cardiac-ml.code-workspace")),
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    app.load_create_preview_state(form, preview);
}

fn demo_manage_base() -> (ManageForm, ManuscriptOverview) {
    let form = ManageForm {
        paper_dir: "/workspace/cardiac-ml-paper".to_owned(),
        sync_strict: true,
        sync_dry_run: false,
        sync_no_prune: false,
        verify_strict: true,
    };
    let overview = ManuscriptOverview {
        valid_manuscript: true,
        target: Some("both".to_owned()),
        output_dir: Some("generated".to_owned()),
        linked_code_dir: Some("../cardiac-ml".to_owned()),
        figures_count: 2,
        tables_count: 1,
        files_count: 1,
        metric_sources_count: 2,
        error: None,
    };
    (form, overview)
}

fn apply_select_scene(app: &mut PaperlinkApp, ctx: &egui::Context) {
    app.set_appearance(ctx, ActiveTab::Manage, true);
    let (form, overview) = demo_manage_base();
    app.load_manage_preview_state(form, overview, None);
    let items = vec![
        CandidateArtifact {
            source_rel: "outputs/roc_curve.pdf".to_owned(),
            category: ArtifactCategory::Figures,
            dest: "fig_roc.pdf".to_owned(),
            selected: true,
            bytes: 48_210,
            in_output_dir: true,
        },
        CandidateArtifact {
            source_rel: "outputs/main_table.tex".to_owned(),
            category: ArtifactCategory::Tables,
            dest: "tab_main.tex".to_owned(),
            selected: true,
            bytes: 2_048,
            in_output_dir: true,
        },
        CandidateArtifact {
            source_rel: "outputs/metrics.json".to_owned(),
            category: ArtifactCategory::Metrics,
            dest: String::new(),
            selected: true,
            bytes: 512,
            in_output_dir: true,
        },
        CandidateArtifact {
            source_rel: "outputs/hyperparams.json".to_owned(),
            category: ArtifactCategory::Files,
            dest: "hyperparams.json".to_owned(),
            selected: true,
            bytes: 840,
            in_output_dir: true,
        },
        CandidateArtifact {
            source_rel: "outputs/debug_scatter.png".to_owned(),
            category: ArtifactCategory::Figures,
            dest: "debug_scatter.png".to_owned(),
            selected: false,
            bytes: 120_400,
            in_output_dir: true,
        },
    ];
    app.load_selector_preview_state(
        PathBuf::from("/workspace/cardiac-ml-paper"),
        PathBuf::from("/workspace/cardiac-ml"),
        items,
        vec![(
            ArtifactCategory::Figures,
            "outputs/ablation/*.pdf".to_owned(),
            "ablation/".to_owned(),
        )],
        vec!["outputs/cohorts.csv".to_owned()],
        true,
    );
}

fn apply_manage_scene(app: &mut PaperlinkApp, ctx: &egui::Context) {
    app.set_appearance(ctx, ActiveTab::Manage, true);
    let (form, overview) = demo_manage_base();
    let result = TaskResult {
        ok: true,
        headline: "Sync complete — verified clean Git commit a1b2c3d4".to_owned(),
        lines: vec![
            LogLine::success("CREATE    figures/ablation/run_1.pdf <- outputs/ablation/run_1.pdf"),
            LogLine::success("CREATE    figures/fig_roc.pdf <- outputs/roc_curve.pdf"),
            LogLine::info("UNCHANGED hyperparams.json <- outputs/hyperparams.json"),
            LogLine::success("UPDATE    results.tex <- outputs/metrics.json,outputs/cohorts.csv"),
            LogLine::success("UPDATE    results.typ <- outputs/metrics.json,outputs/cohorts.csv"),
            LogLine::success("CREATE    tables/tab_main.tex <- outputs/main_table.tex"),
            LogLine::info(
                "MANIFEST  generated/MANIFEST.json updated (6 artifacts, SHA-256 verified)",
            ),
        ],
        created_paper_dir: None,
    };
    app.load_manage_preview_state(form, overview, Some(result));
}

fn save_color_image(path: &std::path::Path, img: &egui::ColorImage) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let width = u32::try_from(img.width()).unwrap_or(1);
    let height = u32::try_from(img.height()).unwrap_or(1);
    let rgba: Vec<u8> = img
        .pixels
        .iter()
        .flat_map(egui::Color32::to_array)
        .collect();
    if let Some(buf) = image::RgbaImage::from_raw(width, height, rgba) {
        let _ = buf.save(path);
    }
}

fn main() -> eframe::Result {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(
            || PathBuf::from("docs/screenshots"),
            |p| p.join("docs").join("screenshots"),
        );

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("paperlink")
            .with_inner_size([780.0, 665.0]),
        ..Default::default()
    };

    eframe::run_native(
        "paperlink",
        options,
        Box::new(move |cc| Ok(Box::new(CaptureHarness::new(cc, out_dir)))),
    )
}
