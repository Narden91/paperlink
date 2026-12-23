//! Command-line argument definitions for `paperlink`.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

/// Link a scientific research codebase to a LaTeX or Typst manuscript repository.
#[derive(Debug, Parser)]
#[command(
    name = "paperlink",
    version,
    about = "Link a scientific research codebase to a separate LaTeX or Typst manuscript repository"
)]
pub struct Cli {
    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Commands,
}

/// Supported `paperlink` subcommands.
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Create a sibling manuscript repository attached to a research codebase.
    Init(InitArgs),
    /// Interactive guided setup wizard for creating a linked manuscript repository.
    Wizard(WizardArgs),
    /// Point an existing manuscript repository at a local checkout of the codebase.
    Link(LinkArgs),
    /// Interactively select codebase figures, tables, files, and metrics for `sync.toml`.
    Select(SelectArgs),
    /// Pull declared figures, tables, files, and metrics into `generated/`.
    Sync(SyncArgs),
    /// Report drift between the codebase, `sync.toml`, and `generated/MANIFEST.json`.
    Status(StatusArgs),
    /// Verify manuscript integrity without requiring the research codebase on disk.
    Verify(VerifyArgs),
    /// Watch `sync.toml` and source directories and re-run `sync` on changes.
    Watch(WatchArgs),
    /// List or inspect built-in and user-installed manuscript templates.
    Template(TemplateArgs),
}

/// Arguments for `paperlink init`.
#[derive(Debug, Clone, Args)]
pub struct InitArgs {
    /// Path to the existing research codebase (default: current directory).
    #[arg(default_value = ".")]
    pub code_dir: PathBuf,

    /// Target directory for the manuscript repository.
    #[arg(long)]
    pub paper: Option<PathBuf>,

    /// Template name (`latex-article`, `typst-article`, or a user template).
    #[arg(long, default_value = "latex-article")]
    pub template: String,

    /// Study slug used for the workspace filename and default document title.
    #[arg(long)]
    pub name: Option<String>,

    /// Skip `git init` in the new manuscript directory.
    #[arg(long)]
    pub no_git: bool,

    /// Skip creating `<parent>/<name>.code-workspace`.
    #[arg(long)]
    pub no_workspace: bool,

    /// Allow initialization into a non-empty target directory without overwriting key files.
    #[arg(long)]
    pub force: bool,

    /// Prompt interactively for codebase folder, manuscript location, and template.
    #[arg(short, long)]
    pub interactive: bool,
}

/// Arguments for `paperlink wizard` (interactive manuscript setup).
#[derive(Debug, Clone, Args)]
pub struct WizardArgs {
    /// Optional default path to the existing research codebase (default: current directory).
    #[arg(default_value = ".")]
    pub code_dir: PathBuf,
}

/// Arguments for `paperlink link`.
#[derive(Debug, Clone, Args)]
pub struct LinkArgs {
    /// Path to the local checkout of the research codebase.
    pub code_dir: PathBuf,

    /// Manuscript root directory (default: walk up from current directory to find `sync.toml`).
    #[arg(long)]
    pub paper: Option<PathBuf>,
}

/// Arguments for `paperlink select`.
#[derive(Debug, Clone, Args)]
pub struct SelectArgs {
    /// Manuscript root directory (default: locate nearest `sync.toml` upward).
    #[arg(long)]
    pub paper: Option<PathBuf>,

    /// Override `code_dir` for this run.
    #[arg(long)]
    pub code: Option<PathBuf>,

    /// Include all file extensions instead of only common artifact types.
    #[arg(long)]
    pub all_files: bool,
}

/// Arguments for `paperlink sync`.
#[derive(Debug, Clone, Args)]
pub struct SyncArgs {
    /// Manuscript root directory (default: locate nearest `sync.toml` upward).
    #[arg(long)]
    pub paper: Option<PathBuf>,

    /// Override `code_dir` for this run.
    #[arg(long)]
    pub code: Option<PathBuf>,

    /// Print planned actions without modifying disk.
    #[arg(long)]
    pub dry_run: bool,

    /// Fail with exit code 3 if `code_dir` is not a clean Git repository with commits.
    #[arg(long)]
    pub strict: bool,

    /// Keep extra files inside `generated/` that are no longer declared in `sync.toml`.
    #[arg(long)]
    pub no_prune: bool,

    /// Print machine-readable JSON summary to stdout.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `paperlink status`.
#[derive(Debug, Clone, Args)]
pub struct StatusArgs {
    /// Manuscript root directory (default: locate nearest `sync.toml` upward).
    #[arg(long)]
    pub paper: Option<PathBuf>,

    /// Override `code_dir` for this run.
    #[arg(long)]
    pub code: Option<PathBuf>,

    /// Exit with code 3 if any drift exists.
    #[arg(long)]
    pub check: bool,

    /// Print machine-readable JSON output to stdout.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `paperlink verify`.
#[derive(Debug, Clone, Args)]
pub struct VerifyArgs {
    /// Manuscript root directory (default: locate nearest `sync.toml` upward).
    #[arg(long)]
    pub paper: Option<PathBuf>,

    /// Treat unused exported keys and unused generated files as errors (exit code 3).
    #[arg(long)]
    pub strict: bool,

    /// Print machine-readable JSON output to stdout.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for `paperlink watch`.
#[derive(Debug, Args)]
pub struct WatchArgs {
    /// Manuscript root directory (default: locate nearest `sync.toml` upward).
    #[arg(long)]
    pub paper: Option<PathBuf>,

    /// Override `code_dir` for this run.
    #[arg(long)]
    pub code: Option<PathBuf>,

    /// Debounce window in milliseconds for coalescing filesystem events.
    #[arg(long, default_value_t = 300)]
    pub debounce_ms: u64,

    /// Enforce `--strict` Git cleanliness checks on each sync.
    #[arg(long)]
    pub strict: bool,
}

/// Arguments for `paperlink template`.
#[derive(Debug, Args)]
pub struct TemplateArgs {
    /// Template subcommand to run.
    #[command(subcommand)]
    pub command: TemplateCommand,
}

/// Subcommands under `paperlink template`.
#[derive(Debug, Subcommand)]
pub enum TemplateCommand {
    /// List available built-in and user templates.
    List,
    /// Print the user template directory path.
    Path,
    /// List files inside a named template.
    Show {
        /// Template name to inspect.
        name: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sync_flags() {
        let cli = Cli::try_parse_from([
            "paperlink",
            "sync",
            "--paper",
            "paper",
            "--code",
            "code",
            "--dry-run",
            "--strict",
            "--no-prune",
            "--json",
        ])
        .unwrap();

        let Commands::Sync(args) = cli.command else {
            panic!("expected sync subcommand");
        };
        assert_eq!(args.paper, Some(PathBuf::from("paper")));
        assert_eq!(args.code, Some(PathBuf::from("code")));
        assert!(args.dry_run);
        assert!(args.strict);
        assert!(args.no_prune);
        assert!(args.json);
    }

    #[test]
    fn parses_init_defaults() {
        let cli = Cli::try_parse_from(["paperlink", "init"]).unwrap();
        let Commands::Init(args) = cli.command else {
            panic!("expected init subcommand");
        };
        assert_eq!(args.code_dir, PathBuf::from("."));
        assert_eq!(args.template, "latex-article");
        assert!(!args.no_git);
        assert!(!args.no_workspace);
        assert!(!args.force);
    }
}
