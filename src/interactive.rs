//! Zero-dependency interactive CLI wizard for `paperlink wizard` and `paperlink init -i`.

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::cli::{InitArgs, SyncArgs};
use crate::config::{
    default_study_name, ensure_outside_code_dir_from, is_valid_single_dir_name,
    strip_verbatim_prefix,
};
use crate::error::{PaperlinkError, Result};
use crate::init::{InitReport, run_init};
use crate::sync::{SyncReport, run_sync};
use crate::templates::list_templates;

/// Confirmed settings collected by the interactive wizard.
#[derive(Debug, Clone)]
pub struct WizardPlan {
    /// Arguments passed directly to [`run_init`].
    pub init_args: InitArgs,
    /// Whether to run `paperlink sync` immediately after initialization.
    pub run_initial_sync: bool,
}

/// Output from a confirmed wizard run.
#[derive(Debug, Clone)]
pub struct WizardCompleted {
    /// Initialization summary.
    pub init: InitReport,
    /// Initial sync summary if requested.
    pub sync: Option<SyncReport>,
}

/// Result of executing [`run_init_wizard`].
#[derive(Debug, Clone)]
pub enum WizardOutcome {
    /// User confirmed and initialization (plus optional initial sync) completed.
    Completed(Box<WizardCompleted>),
    /// User declined at the confirmation prompt; nothing was written to disk.
    Cancelled,
}

/// Prompt interactively for codebase folder, manuscript location, template, and options.
///
/// Uses generic `BufRead` / `Write` streams so prompts are unit-testable without a TTY.
pub fn prompt_init_wizard<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    defaults: &InitArgs,
    config_dir_override: Option<&Path>,
) -> Result<Option<WizardPlan>> {
    let cwd = std::env::current_dir().map_err(PaperlinkError::io_plain)?;
    prompt_init_wizard_in_dir(reader, writer, defaults, &cwd, config_dir_override)
}

fn prompt_init_wizard_in_dir<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    defaults: &InitArgs,
    cwd: &Path,
    config_dir_override: Option<&Path>,
) -> Result<Option<WizardPlan>> {
    writeln!(writer, "paperlink setup wizard").map_err(PaperlinkError::io_plain)?;
    writeln!(
        writer,
        "Press Enter to accept the default value in [brackets].\n"
    )
    .map_err(PaperlinkError::io_plain)?;

    let (code_dir, canonical_code) = prompt_code_dir(reader, writer, &defaults.code_dir, cwd)?;
    let clean_code = strip_verbatim_prefix(&canonical_code);

    let default_name = defaults
        .name
        .clone()
        .unwrap_or_else(|| default_study_name(&clean_code));

    let default_parent = defaults
        .paper
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| clean_code.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| cwd.to_path_buf());

    let study_name = prompt_text(reader, writer, "Study name", &default_name)?;

    let default_folder_name = defaults
        .paper
        .as_ref()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{study_name}-paper"));

    let paper_dir = prompt_paper_dir(
        reader,
        writer,
        &canonical_code,
        cwd,
        &default_parent,
        &default_folder_name,
    )?;

    let template = prompt_template(reader, writer, &defaults.template, config_dir_override)?;

    let init_git = prompt_yes_no(
        reader,
        writer,
        "Initialize Git repository in manuscript folder?",
        !defaults.no_git,
    )?;
    let create_workspace = prompt_yes_no(
        reader,
        writer,
        "Create VS Code .code-workspace file?",
        !defaults.no_workspace,
    )?;
    let run_initial_sync = prompt_yes_no(
        reader,
        writer,
        "Run initial `paperlink sync` after creation?",
        true,
    )?;

    writeln!(writer, "\nSummary:").map_err(PaperlinkError::io_plain)?;
    writeln!(writer, "  Codebase folder:   {}", clean_code.display())
        .map_err(PaperlinkError::io_plain)?;
    writeln!(writer, "  Manuscript folder: {}", paper_dir.display())
        .map_err(PaperlinkError::io_plain)?;
    writeln!(writer, "  Study name:        {study_name}").map_err(PaperlinkError::io_plain)?;
    writeln!(writer, "  Template:          {template}").map_err(PaperlinkError::io_plain)?;
    writeln!(
        writer,
        "  Git init:          {}",
        if init_git { "yes" } else { "no" }
    )
    .map_err(PaperlinkError::io_plain)?;
    writeln!(
        writer,
        "  VS Code workspace: {}",
        if create_workspace { "yes" } else { "no" }
    )
    .map_err(PaperlinkError::io_plain)?;
    writeln!(
        writer,
        "  Initial sync:      {}\n",
        if run_initial_sync { "yes" } else { "no" }
    )
    .map_err(PaperlinkError::io_plain)?;

    if !prompt_yes_no(reader, writer, "Create manuscript now?", true)? {
        return Ok(None);
    }

    Ok(Some(WizardPlan {
        init_args: InitArgs {
            code_dir,
            paper: Some(paper_dir),
            template,
            name: Some(study_name),
            no_git: !init_git,
            no_workspace: !create_workspace,
            force: defaults.force,
            interactive: false,
        },
        run_initial_sync,
    }))
}

/// Run the interactive wizard end to end: prompt, confirm, initialize, and optionally sync.
pub fn run_init_wizard<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    defaults: &InitArgs,
    cwd: &Path,
    config_dir_override: Option<&Path>,
) -> Result<WizardOutcome> {
    let Some(plan) = prompt_init_wizard_in_dir(reader, writer, defaults, cwd, config_dir_override)?
    else {
        return Ok(WizardOutcome::Cancelled);
    };

    let init = run_init(&plan.init_args, config_dir_override)?;
    let sync = if plan.run_initial_sync {
        let sync_args = SyncArgs {
            paper: Some(init.paper_dir.clone()),
            code: None,
            dry_run: false,
            strict: false,
            no_prune: false,
            json: false,
        };
        Some(run_sync(&sync_args, cwd, None)?)
    } else {
        None
    };

    Ok(WizardOutcome::Completed(Box::new(WizardCompleted {
        init,
        sync,
    })))
}

fn prompt_code_dir<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    default: &Path,
    cwd: &Path,
) -> Result<(PathBuf, PathBuf)> {
    let default_display = default.to_string_lossy().into_owned();
    loop {
        let raw = read_line_with_default(reader, writer, "Codebase folder", &default_display)?;
        let typed = PathBuf::from(strip_surrounding_quotes(&raw));
        let candidate = if typed.is_absolute() {
            typed
        } else {
            cwd.join(typed)
        };
        if candidate.is_dir() {
            let canonical =
                fs::canonicalize(&candidate).map_err(|e| PaperlinkError::io(&candidate, e))?;
            return Ok((strip_verbatim_prefix(&canonical), canonical));
        }
        writeln!(
            writer,
            "  Directory not found: {}. Enter an existing codebase folder.",
            candidate.display()
        )
        .map_err(PaperlinkError::io_plain)?;
    }
}

fn prompt_paper_dir<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    canonical_code: &Path,
    cwd: &Path,
    default_parent: &Path,
    default_folder_name: &str,
) -> Result<PathBuf> {
    let parent_default = default_parent.to_string_lossy().into_owned();
    loop {
        let parent_raw = read_line_with_default(
            reader,
            writer,
            "Parent folder for manuscript",
            &parent_default,
        )?;
        let folder_raw = read_line_with_default(
            reader,
            writer,
            "Manuscript folder name",
            default_folder_name,
        )?;

        let parent_path = PathBuf::from(strip_surrounding_quotes(&parent_raw));
        let folder_name = strip_surrounding_quotes(&folder_raw);
        if !is_valid_single_dir_name(folder_name) {
            writeln!(
                writer,
                "  Invalid folder name `{folder_name}`. Use a single folder name without slashes."
            )
            .map_err(PaperlinkError::io_plain)?;
            continue;
        }

        let target = parent_path.join(folder_name);
        match ensure_outside_code_dir_from(canonical_code, cwd, &target) {
            Ok(safe_target) => return Ok(safe_target),
            Err(err) => {
                writeln!(
                    writer,
                    "  {err}. Choose a location outside the codebase folder."
                )
                .map_err(PaperlinkError::io_plain)?;
            }
        }
    }
}

fn prompt_template<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    default_template: &str,
    config_dir_override: Option<&Path>,
) -> Result<String> {
    let templates = list_templates(config_dir_override)?;
    writeln!(writer, "\nAvailable manuscript templates:").map_err(PaperlinkError::io_plain)?;
    for (idx, (name, source)) in templates.iter().enumerate() {
        let marker = if name == default_template {
            " [default]"
        } else {
            ""
        };
        writeln!(
            writer,
            "  [{}] {} ({}){marker}",
            idx + 1,
            name,
            source.as_str()
        )
        .map_err(PaperlinkError::io_plain)?;
    }

    loop {
        let raw = read_line_with_default(
            reader,
            writer,
            "Choose template (number or name)",
            default_template,
        )?;
        let trimmed = raw.trim();
        if let Ok(num) = trimmed.parse::<usize>() {
            if num >= 1 && num <= templates.len() {
                return Ok(templates[num - 1].0.clone());
            }
        }
        if let Some((found, _)) = templates.iter().find(|(name, _)| name == trimmed) {
            return Ok(found.clone());
        }
        writeln!(
            writer,
            "  Unknown template `{trimmed}`. Enter a number 1..{} or a listed name.",
            templates.len()
        )
        .map_err(PaperlinkError::io_plain)?;
    }
}

fn prompt_text<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    label: &str,
    default: &str,
) -> Result<String> {
    let raw = read_line_with_default(reader, writer, label, default)?;
    Ok(strip_surrounding_quotes(&raw).to_owned())
}

fn prompt_yes_no<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    question: &str,
    default_yes: bool,
) -> Result<bool> {
    let hint = if default_yes { "Y/n" } else { "y/N" };
    loop {
        write!(writer, "{question} [{hint}]: ").map_err(PaperlinkError::io_plain)?;
        writer.flush().map_err(PaperlinkError::io_plain)?;
        let line = read_single_line(reader)?;
        match line.trim().to_ascii_lowercase().as_str() {
            "" => return Ok(default_yes),
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            other => {
                writeln!(writer, "  Please answer y or n (got `{other}`).")
                    .map_err(PaperlinkError::io_plain)?;
            }
        }
    }
}

fn read_line_with_default<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    label: &str,
    default: &str,
) -> Result<String> {
    write!(writer, "{label} [{default}]: ").map_err(PaperlinkError::io_plain)?;
    writer.flush().map_err(PaperlinkError::io_plain)?;
    let line = read_single_line(reader)?;
    let trimmed = line.trim();
    if trimmed.is_empty() {
        Ok(default.to_owned())
    } else {
        Ok(trimmed.to_owned())
    }
}

fn read_single_line<R: BufRead>(reader: &mut R) -> Result<String> {
    let mut buf = String::new();
    let n = reader
        .read_line(&mut buf)
        .map_err(PaperlinkError::io_plain)?;
    if n == 0 {
        return Err(PaperlinkError::Io {
            path: None,
            source: std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "interactive input closed unexpectedly",
            ),
        });
    }
    Ok(buf)
}

fn strip_surrounding_quotes(s: &str) -> &str {
    let trimmed = s.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        if (bytes[0] == b'"' && bytes[trimmed.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[trimmed.len() - 1] == b'\'')
        {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn wizard_creates_manuscript_and_runs_initial_sync_from_piped_answers() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("bio-study");
        let dest_parent = root.path().join("papers");
        fs::create_dir_all(&code).unwrap();
        fs::create_dir_all(&dest_parent).unwrap();

        let answers = format!(
            "{}\nmy-study\n{}\nmy-paper\n2\nn\nn\ny\ny\n",
            code.display(),
            dest_parent.display()
        );
        let mut reader = Cursor::new(answers.into_bytes());
        let mut output = Vec::new();

        let defaults = InitArgs {
            code_dir: PathBuf::from("."),
            paper: None,
            template: "latex-article".to_owned(),
            name: None,
            no_git: false,
            no_workspace: false,
            force: false,
            interactive: true,
        };

        let outcome = run_init_wizard(
            &mut reader,
            &mut output,
            &defaults,
            root.path(),
            Some(root.path()),
        )
        .unwrap();

        let WizardOutcome::Completed(done) = outcome else {
            panic!("expected completed wizard");
        };
        let init = done.init;
        let sync = done.sync;
        assert_eq!(
            init.paper_dir,
            strip_verbatim_prefix(&fs::canonicalize(&dest_parent).unwrap()).join("my-paper")
        );
        assert!(init.paper_dir.join("main.typ").is_file());
        assert!(init.paper_dir.join("generated/results.typ").is_file());
        assert!(init.paper_dir.join("generated/MANIFEST.json").is_file());
        assert!(sync.is_some());
    }

    #[test]
    fn wizard_cancels_without_writing_when_user_declines() {
        let root = TempDir::new().unwrap();
        let code = root.path().join("bio-study");
        fs::create_dir_all(&code).unwrap();

        let answers = format!("{}\n\n\n\n1\nn\nn\nn\nn\n", code.display());
        let mut reader = Cursor::new(answers.into_bytes());
        let mut output = Vec::new();

        let defaults = InitArgs {
            code_dir: code.clone(),
            paper: None,
            template: "latex-article".to_owned(),
            name: None,
            no_git: false,
            no_workspace: false,
            force: false,
            interactive: true,
        };

        let outcome = run_init_wizard(
            &mut reader,
            &mut output,
            &defaults,
            root.path(),
            Some(root.path()),
        )
        .unwrap();

        assert!(matches!(outcome, WizardOutcome::Cancelled));
        assert!(!root.path().join("bio-study-paper").exists());
    }
}
