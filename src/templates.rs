//! Embedded built-in templates and user-installed template discovery.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::config::{path_to_slash_string, validate_relative_path};
use crate::error::{PaperlinkError, Result};

/// Origin of a manuscript template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateSource {
    /// Compiled directly into the `paperlink` binary.
    BuiltIn,
    /// Loaded from `<config_dir>/paperlink/templates/<name>`.
    User,
}

impl TemplateSource {
    /// Display label (`"built-in"` or `"user"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "built-in",
            Self::User => "user",
        }
    }
}

/// One file inside a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateFile {
    /// Relative destination path inside the manuscript directory (using `/` separators).
    pub rel_path: String,
    /// Raw file bytes (UTF-8 templates support `{{study_name}}` substitution).
    pub bytes: Vec<u8>,
}

/// Resolved manuscript template ready for `init` or inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// Template name.
    pub name: String,
    /// Built-in or user-installed origin.
    pub source: TemplateSource,
    /// Files sorted lexicographically by `rel_path`.
    pub files: Vec<TemplateFile>,
}

/// Return `<config_dir>/paperlink/templates` using an optional override for tests.
#[must_use]
pub fn user_templates_dir(config_dir_override: Option<&Path>) -> Option<PathBuf> {
    let base = match config_dir_override {
        Some(dir) => Some(dir.to_path_buf()),
        None => dirs::config_dir(),
    }?;
    Some(base.join("paperlink").join("templates"))
}

/// List all available templates (user templates override built-ins of the same name).
pub fn list_templates(config_dir_override: Option<&Path>) -> Result<Vec<(String, TemplateSource)>> {
    let mut map: BTreeMap<String, TemplateSource> = BTreeMap::new();
    map.insert("latex-article".to_owned(), TemplateSource::BuiltIn);
    map.insert("typst-article".to_owned(), TemplateSource::BuiltIn);

    if let Some(dir) = user_templates_dir(config_dir_override) {
        if dir.is_dir() {
            for entry_res in fs::read_dir(&dir).map_err(|e| PaperlinkError::io(&dir, e))? {
                let entry = entry_res.map_err(|e| PaperlinkError::io(&dir, e))?;
                if entry.path().is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !name.starts_with('.') {
                        map.insert(name, TemplateSource::User);
                    }
                }
            }
        }
    }

    Ok(map.into_iter().collect())
}

/// Resolve a template by name, checking `<config_dir>/paperlink/templates/<name>` first
/// and falling back to built-in embedded templates.
pub fn resolve_template(name: &str, config_dir_override: Option<&Path>) -> Result<Template> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(PaperlinkError::TemplateNotFound {
            name: name.to_owned(),
        });
    }

    if let Some(user_dir) = user_templates_dir(config_dir_override) {
        let candidate = user_dir.join(name);
        if candidate.is_dir() {
            return load_user_template(name, &candidate);
        }
    }

    match name {
        "latex-article" => Ok(builtin_latex_article()),
        "typst-article" => Ok(builtin_typst_article()),
        _ => Err(PaperlinkError::TemplateNotFound {
            name: name.to_owned(),
        }),
    }
}

/// Replace `{{study_name}}` placeholders in UTF-8 template files and normalize line endings to `\n`.
/// Non-UTF-8 binary files in user templates are returned unchanged.
#[must_use]
pub fn substitute_study_name(bytes: &[u8], study_name: &str) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) => text
            .replace("\r\n", "\n")
            .replace("{{study_name}}", study_name)
            .into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

fn load_user_template(name: &str, dir: &Path) -> Result<Template> {
    let mut files: Vec<TemplateFile> = Vec::new();
    for entry_res in WalkDir::new(dir).follow_links(false) {
        let entry = entry_res.map_err(|e| {
            let path = e.path().map(Path::to_path_buf);
            match e.into_io_error() {
                Some(io_err) => PaperlinkError::Io {
                    path,
                    source: io_err,
                },
                None => PaperlinkError::Io {
                    path,
                    source: std::io::Error::other("template walk failed"),
                },
            }
        })?;
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(dir)
            .map_err(|_| PaperlinkError::PathTraversal {
                path: entry.path().to_path_buf(),
                reason: "template entry escaped template directory".to_owned(),
            })?;
        let clean_rel = validate_relative_path(rel)?;
        let rel_path = path_to_slash_string(&clean_rel);
        let bytes = fs::read(entry.path()).map_err(|e| PaperlinkError::io(entry.path(), e))?;
        files.push(TemplateFile { rel_path, bytes });
    }
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    Ok(Template {
        name: name.to_owned(),
        source: TemplateSource::User,
        files,
    })
}

fn builtin_latex_article() -> Template {
    let mut files = vec![
        text_file(
            ".gitignore",
            include_str!("../templates/latex-article/.gitignore"),
        ),
        text_file(
            ".latexmkrc",
            include_str!("../templates/latex-article/.latexmkrc"),
        ),
        text_file(
            "main.tex",
            include_str!("../templates/latex-article/main.tex"),
        ),
        text_file(
            "references.bib",
            include_str!("../templates/latex-article/references.bib"),
        ),
        text_file(
            "sections/01_introduction.tex",
            include_str!("../templates/latex-article/sections/01_introduction.tex"),
        ),
        text_file(
            "sync.toml",
            include_str!("../templates/latex-article/sync.toml"),
        ),
    ];
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Template {
        name: "latex-article".to_owned(),
        source: TemplateSource::BuiltIn,
        files,
    }
}

fn builtin_typst_article() -> Template {
    let mut files = vec![
        text_file(
            ".gitignore",
            include_str!("../templates/typst-article/.gitignore"),
        ),
        text_file(
            "main.typ",
            include_str!("../templates/typst-article/main.typ"),
        ),
        text_file(
            "references.bib",
            include_str!("../templates/typst-article/references.bib"),
        ),
        text_file(
            "sync.toml",
            include_str!("../templates/typst-article/sync.toml"),
        ),
    ];
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Template {
        name: "typst-article".to_owned(),
        source: TemplateSource::BuiltIn,
        files,
    }
}

fn text_file(rel_path: &str, content: &str) -> TemplateFile {
    TemplateFile {
        rel_path: rel_path.to_owned(),
        bytes: content.replace("\r\n", "\n").into_bytes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn resolves_builtin_templates_and_substitutes_study_name() {
        let dir = TempDir::new().unwrap();
        let latex = resolve_template("latex-article", Some(dir.path())).unwrap();
        assert_eq!(latex.source, TemplateSource::BuiltIn);
        assert!(latex.files.iter().any(|f| f.rel_path == "main.tex"));
        assert!(latex.files.iter().any(|f| f.rel_path == "sync.toml"));

        let main_tex = latex
            .files
            .iter()
            .find(|f| f.rel_path == "main.tex")
            .unwrap();
        let rendered =
            String::from_utf8(substitute_study_name(&main_tex.bytes, "my-study")).unwrap();
        assert!(rendered.contains(r"\title{my-study}"));
        assert!(!rendered.contains("{{study_name}}"));

        let typst = resolve_template("typst-article", Some(dir.path())).unwrap();
        assert_eq!(typst.source, TemplateSource::BuiltIn);
        assert!(typst.files.iter().any(|f| f.rel_path == "main.typ"));
    }

    #[test]
    fn user_template_overrides_builtin() {
        let dir = TempDir::new().unwrap();
        let custom_dir = dir
            .path()
            .join("paperlink")
            .join("templates")
            .join("latex-article");
        fs::create_dir_all(&custom_dir).unwrap();
        fs::write(custom_dir.join("main.tex"), "% custom {{study_name}}\n").unwrap();

        let tpl = resolve_template("latex-article", Some(dir.path())).unwrap();
        assert_eq!(tpl.source, TemplateSource::User);
        assert_eq!(tpl.files.len(), 1);

        let listed = list_templates(Some(dir.path())).unwrap();
        assert!(listed.contains(&("latex-article".to_owned(), TemplateSource::User)));
        assert!(listed.contains(&("typst-article".to_owned(), TemplateSource::BuiltIn)));
    }

    #[test]
    fn rejects_unknown_or_traversal_template_names() {
        let dir = TempDir::new().unwrap();
        assert!(matches!(
            resolve_template("../evil", Some(dir.path())),
            Err(PaperlinkError::TemplateNotFound { .. })
        ));
        assert!(matches!(
            resolve_template("does-not-exist", Some(dir.path())),
            Err(PaperlinkError::TemplateNotFound { .. })
        ));
    }
}
