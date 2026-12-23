//! `paperlink verify`: standalone manuscript integrity check that works without
//! `code_dir` on disk.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

use crate::cli::VerifyArgs;
use crate::config::{
    MANIFEST_FILENAME, SyncConfig, find_paper_root, load_sync_config, path_to_slash_string,
    validate_path_within_dir, validate_relative_path,
};
use crate::error::{PaperlinkError, Result};
use crate::hash::sha256_file;
use crate::manifest::{ArtifactEntry, load_manifest};

const GRAPHICS_IMPLICIT_EXTS: &[&str] = &[".pdf", ".png", ".jpg", ".jpeg", ".eps"];
const TYPST_DICT_METHODS: &[&str] = &[
    "at", "keys", "values", "pairs", "len", "remove", "insert", "contains",
];

/// Tampered generated file whose on-disk SHA-256 differs from `MANIFEST.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TamperedFile {
    /// Path relative to `output.dir`.
    pub dest: String,
    /// SHA-256 recorded in `MANIFEST.json`.
    pub expected_sha256: String,
    /// SHA-256 currently on disk.
    pub actual_sha256: String,
}

/// Reference to a macro key or generated artifact that could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingReference {
    /// Manuscript file relative to `paper_dir`.
    pub file: String,
    /// 1-based line number.
    pub line: usize,
    /// Missing key name or artifact path.
    pub target: String,
}

/// Complete verification result produced by [`compute_verify`].
#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    /// Manuscript root path.
    pub paper_dir: String,
    /// Whether `MANIFEST.json` was present.
    pub manifest_present: bool,
    /// Manifest-listed files missing on disk.
    pub missing_manifest_files: Vec<String>,
    /// Manifest-listed files whose on-disk SHA-256 differs from the manifest.
    pub tampered_files: Vec<TamperedFile>,
    /// Macro keys referenced in `.tex`/`.typ` that are not exported.
    pub missing_macro_keys: Vec<MissingReference>,
    /// Generated artifact paths referenced in `.tex`/`.typ` that do not exist.
    pub missing_artifact_refs: Vec<MissingReference>,
    /// Exported metric keys not referenced anywhere in the manuscript.
    pub unused_keys: Vec<String>,
    /// Generated files in `MANIFEST.json` not referenced anywhere in the manuscript.
    pub unused_artifacts: Vec<String>,
    /// Overall pass/fail verdict (respecting `--strict`).
    pub ok: bool,
}

/// Compute the standalone verification report for a manuscript directory.
pub fn compute_verify(args: &VerifyArgs, cwd: &Path) -> Result<VerifyReport> {
    let paper_dir = find_paper_root(args.paper.as_deref(), cwd)?;
    let canonical_paper =
        fs::canonicalize(&paper_dir).map_err(|e| PaperlinkError::io(&paper_dir, e))?;
    let cfg = load_sync_config(&paper_dir)?;
    validate_path_within_dir(&canonical_paper, &cfg.output.dir)?;

    let output_dir = paper_dir.join(&cfg.output.dir);
    let output_dir_slash = path_to_slash_string(&cfg.output.dir);
    let canonical_output = if output_dir.exists() {
        let canonical =
            fs::canonicalize(&output_dir).map_err(|e| PaperlinkError::io(&output_dir, e))?;
        if !canonical.starts_with(&canonical_paper) {
            return Err(PaperlinkError::PathTraversal {
                path: output_dir,
                reason: "output directory escaped paper_dir".to_owned(),
            });
        }
        validate_path_within_dir(&canonical, Path::new(MANIFEST_FILENAME))?;
        Some(canonical)
    } else {
        None
    };

    let manifest = load_manifest(&output_dir)?;
    let mut missing_manifest_files: Vec<String> = Vec::new();
    let mut tampered_files: Vec<TamperedFile> = Vec::new();
    let mut manifest_entries: Vec<ArtifactEntry> = Vec::new();

    if let Some(ref m) = manifest {
        manifest_entries.clone_from(&m.artifacts);
        for entry in &m.artifacts {
            let rel = validate_relative_path(Path::new(&entry.dest))?;
            if let Some(ref canon_out) = canonical_output {
                validate_path_within_dir(canon_out, &rel)?;
            }
            let abs = output_dir.join(&rel);
            if !abs.is_file() {
                missing_manifest_files.push(entry.dest.clone());
                continue;
            }
            let (actual_sha, _) = sha256_file(&abs)?;
            if actual_sha != entry.sha256 {
                tampered_files.push(TamperedFile {
                    dest: entry.dest.clone(),
                    expected_sha256: entry.sha256.clone(),
                    actual_sha256: actual_sha,
                });
            }
        }
    }

    let defined_latex_keys = if cfg.output.target.includes_latex() {
        if let Some(ref canon_out) = canonical_output {
            validate_path_within_dir(canon_out, Path::new(&cfg.metrics.latex_file))?;
        }
        parse_defined_latex_keys(&output_dir.join(&cfg.metrics.latex_file))?
    } else {
        BTreeSet::new()
    };

    let defined_typst_keys = if cfg.output.target.includes_typst() {
        if let Some(ref canon_out) = canonical_output {
            validate_path_within_dir(canon_out, Path::new(&cfg.metrics.typst_file))?;
        }
        parse_defined_typst_keys(&output_dir.join(&cfg.metrics.typst_file))?
    } else {
        BTreeSet::new()
    };

    let manifest_dests: BTreeSet<String> =
        manifest_entries.iter().map(|a| a.dest.clone()).collect();

    let mut referenced_latex_keys: BTreeSet<String> = BTreeSet::new();
    let mut referenced_typst_keys: BTreeSet<String> = BTreeSet::new();
    let mut referenced_artifacts: BTreeSet<String> = BTreeSet::new();
    let mut missing_macro_keys: Vec<MissingReference> = Vec::new();
    let mut missing_artifact_refs: Vec<MissingReference> = Vec::new();

    let source_files = collect_manuscript_sources(&paper_dir, &cfg)?;

    for (rel_slash, abs_path, ext) in source_files {
        let raw = fs::read_to_string(&abs_path).map_err(|e| PaperlinkError::io(&abs_path, e))?;
        match ext.as_str() {
            "tex" => {
                let stripped = strip_latex_comments(&raw);
                for (line, key) in extract_latex_res_calls(&stripped) {
                    referenced_latex_keys.insert(key.clone());
                    if !defined_latex_keys.contains(&key) {
                        missing_macro_keys.push(MissingReference {
                            file: rel_slash.clone(),
                            line,
                            target: key,
                        });
                    }
                }
                for (line, kind, raw_path) in extract_latex_asset_refs(&stripped) {
                    check_asset_reference(
                        &paper_dir,
                        &output_dir,
                        &output_dir_slash,
                        &manifest_dests,
                        &rel_slash,
                        line,
                        kind,
                        &raw_path,
                        &mut referenced_artifacts,
                        &mut missing_artifact_refs,
                    );
                }
            }
            "typ" => {
                let stripped = strip_typst_comments(&raw);
                for (line, key) in extract_typst_res_calls(&stripped) {
                    referenced_typst_keys.insert(key.clone());
                    if !defined_typst_keys.contains(&key) {
                        missing_macro_keys.push(MissingReference {
                            file: rel_slash.clone(),
                            line,
                            target: key,
                        });
                    }
                }
                for (line, raw_path) in extract_typst_asset_refs(&stripped) {
                    check_asset_reference(
                        &paper_dir,
                        &output_dir,
                        &output_dir_slash,
                        &manifest_dests,
                        &rel_slash,
                        line,
                        AssetRefKind::TypstAsset,
                        &raw_path,
                        &mut referenced_artifacts,
                        &mut missing_artifact_refs,
                    );
                }
            }
            _ => {}
        }
    }

    let mut unused_keys_set: BTreeSet<String> = BTreeSet::new();
    for key in &defined_latex_keys {
        if !referenced_latex_keys.contains(key) {
            unused_keys_set.insert(key.clone());
        }
    }
    for key in &defined_typst_keys {
        if !referenced_typst_keys.contains(key) {
            unused_keys_set.insert(key.clone());
        }
    }

    let unused_artifacts: Vec<String> = manifest_dests
        .iter()
        .filter(|dest| !referenced_artifacts.contains(*dest))
        .cloned()
        .collect();

    let unused_keys: Vec<String> = unused_keys_set.into_iter().collect();

    let has_hard_errors = manifest.is_none()
        || !missing_manifest_files.is_empty()
        || !tampered_files.is_empty()
        || !missing_macro_keys.is_empty()
        || !missing_artifact_refs.is_empty();

    let has_strict_errors =
        args.strict && (!unused_keys.is_empty() || !unused_artifacts.is_empty());

    Ok(VerifyReport {
        paper_dir: path_to_slash_string(&paper_dir),
        manifest_present: manifest.is_some(),
        missing_manifest_files,
        tampered_files,
        missing_macro_keys,
        missing_artifact_refs,
        unused_keys,
        unused_artifacts,
        ok: !(has_hard_errors || has_strict_errors),
    })
}

/// Convert a failing [`VerifyReport`] into `Err(PaperlinkError::VerificationFailed)`.
pub fn enforce_verify_report(report: &VerifyReport, strict: bool) -> Result<()> {
    if report.ok {
        return Ok(());
    }
    let mut reasons: Vec<String> = Vec::new();
    if !report.manifest_present {
        reasons.push("MANIFEST.json missing".to_owned());
    }
    if !report.missing_manifest_files.is_empty() {
        reasons.push(format!(
            "{} missing generated file(s)",
            report.missing_manifest_files.len()
        ));
    }
    if !report.tampered_files.is_empty() {
        reasons.push(format!(
            "{} tampered generated file(s)",
            report.tampered_files.len()
        ));
    }
    if !report.missing_macro_keys.is_empty() {
        reasons.push(format!(
            "{} undefined macro key(s)",
            report.missing_macro_keys.len()
        ));
    }
    if !report.missing_artifact_refs.is_empty() {
        reasons.push(format!(
            "{} missing artifact reference(s)",
            report.missing_artifact_refs.len()
        ));
    }
    if strict && !report.unused_keys.is_empty() {
        reasons.push(format!("{} unused metric key(s)", report.unused_keys.len()));
    }
    if strict && !report.unused_artifacts.is_empty() {
        reasons.push(format!(
            "{} unused generated file(s)",
            report.unused_artifacts.len()
        ));
    }
    Err(PaperlinkError::VerificationFailed {
        summary: reasons.join(", "),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetRefKind {
    IncludeGraphics,
    LatexInput,
    TypstAsset,
}

#[allow(clippy::too_many_arguments)]
fn check_asset_reference(
    paper_dir: &Path,
    output_dir: &Path,
    output_dir_slash: &str,
    manifest_dests: &BTreeSet<String>,
    source_file: &str,
    line: usize,
    kind: AssetRefKind,
    raw_path: &str,
    referenced_artifacts: &mut BTreeSet<String>,
    missing_artifact_refs: &mut Vec<MissingReference>,
) {
    let norm_raw = raw_path.trim().replace('\\', "/");
    if norm_raw.is_empty() {
        return;
    }

    let resolved_norm = if kind == AssetRefKind::TypstAsset {
        resolve_typst_asset_path(source_file, &norm_raw)
    } else {
        Some(norm_raw.strip_prefix("./").unwrap_or(&norm_raw).to_owned())
    };
    let Some(norm) = resolved_norm else {
        return;
    };
    if norm.is_empty() {
        return;
    }

    if let Some(rel_under_gen) = strip_dir_prefix(&norm, output_dir_slash) {
        if let Some(matched) = resolve_generated_target(output_dir, rel_under_gen, kind) {
            referenced_artifacts.insert(matched);
        } else {
            missing_artifact_refs.push(MissingReference {
                file: source_file.to_owned(),
                line,
                target: raw_path.trim().to_owned(),
            });
        }
        return;
    }

    // Also resolve `figures/...` or `tables/...` when matching an artifact inside `generated/`
    // (for example when a manuscript sets `\graphicspath{{generated/}}`).
    if norm.starts_with("figures/") || norm.starts_with("tables/") {
        if let Some(matched) = resolve_generated_target(output_dir, &norm, kind) {
            if manifest_dests.contains(&matched) {
                referenced_artifacts.insert(matched);
                return;
            }
        }
    }

    // If `figures/...` or `tables/...` does not exist in `paper_dir` either, check if it matches
    // a missing manifest entry so broken generated links are still caught.
    if (norm.starts_with("figures/") || norm.starts_with("tables/"))
        && resolve_generated_target(paper_dir, &norm, kind).is_none()
        && candidate_paths_for(&norm, kind)
            .iter()
            .any(|cand| manifest_dests.contains(cand))
    {
        missing_artifact_refs.push(MissingReference {
            file: source_file.to_owned(),
            line,
            target: raw_path.trim().to_owned(),
        });
    }
}

/// Resolve a Typst asset path to a manuscript-root-relative `/` path.
/// Leading `/` is project-root relative; relative paths resolve against `source_file`'s parent.
fn resolve_typst_asset_path(source_file: &str, raw_slash: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    let tail = if let Some(rooted) = raw_slash.strip_prefix('/') {
        rooted
    } else {
        if let Some((parent, _)) = source_file.rsplit_once('/') {
            for seg in parent.split('/') {
                if !seg.is_empty() && seg != "." {
                    parts.push(seg);
                }
            }
        }
        raw_slash
    };

    for seg in tail.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn strip_dir_prefix<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)?.strip_prefix('/')
}

fn resolve_generated_target(base_dir: &Path, rel: &str, kind: AssetRefKind) -> Option<String> {
    for candidate in candidate_paths_for(rel, kind) {
        let Ok(clean) = validate_relative_path(Path::new(&candidate)) else {
            continue;
        };
        if base_dir.join(&clean).is_file() {
            return Some(path_to_slash_string(&clean));
        }
    }
    None
}

fn candidate_paths_for(rel: &str, kind: AssetRefKind) -> Vec<String> {
    let mut out = vec![rel.to_owned()];
    let has_ext = Path::new(rel).extension().is_some();
    if !has_ext {
        match kind {
            AssetRefKind::IncludeGraphics => {
                for ext in GRAPHICS_IMPLICIT_EXTS {
                    out.push(format!("{rel}{ext}"));
                }
            }
            AssetRefKind::LatexInput => {
                out.push(format!("{rel}.tex"));
            }
            AssetRefKind::TypstAsset => {}
        }
    }
    out
}

fn collect_manuscript_sources(
    paper_dir: &Path,
    cfg: &SyncConfig,
) -> Result<Vec<(String, PathBuf, String)>> {
    let output_dir_slash = path_to_slash_string(&cfg.output.dir);
    let mut files: Vec<(String, PathBuf, String)> = Vec::new();

    for entry_res in WalkDir::new(paper_dir).follow_links(false) {
        let entry = entry_res?;
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(paper_dir) else {
            continue;
        };
        let rel_slash = path_to_slash_string(rel);

        if is_excluded_manuscript_path(&rel_slash, &output_dir_slash) {
            continue;
        }

        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        if ext == "tex" || ext == "typ" {
            files.push((rel_slash, entry.into_path(), ext));
        }
    }

    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn is_excluded_manuscript_path(rel_slash: &str, output_dir_slash: &str) -> bool {
    rel_slash == ".git"
        || rel_slash.starts_with(".git/")
        || rel_slash == "build"
        || rel_slash.starts_with("build/")
        || rel_slash == output_dir_slash
        || strip_dir_prefix(rel_slash, output_dir_slash).is_some()
}

/// Strip LaTeX `%` comments line by line, ignoring escaped `\%` (odd number of preceding `\`).
#[must_use]
pub fn strip_latex_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.split('\n') {
        let clean_line = line.strip_suffix('\r').unwrap_or(line);
        let mut backslashes = 0usize;
        let mut cutoff = clean_line.len();
        for (idx, ch) in clean_line.char_indices() {
            if ch == '\\' {
                backslashes += 1;
            } else if ch == '%' && backslashes % 2 == 0 {
                cutoff = idx;
                break;
            } else {
                backslashes = 0;
            }
        }
        out.push_str(&clean_line[..cutoff]);
        out.push('\n');
    }
    out
}

/// Strip Typst `//` line comments and nested `/* ... */` block comments while preserving
/// code string literals, raw backtick spans, bare URLs, prose quotes/inch marks, and line numbers.
#[must_use]
pub fn strip_typst_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_string = false;
    // Track nested delimiters: `b'('` enters code mode, `b'['` enters content/markup mode.
    let mut delim_stack: Vec<u8> = Vec::new();
    let mut block_depth = 0usize;

    while i < bytes.len() {
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                block_depth += 1;
                out.push_str("  ");
                i += 2;
            } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                out.push_str("  ");
                i += 2;
            } else if bytes[i] == b'\n' {
                out.push('\n');
                i += 1;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }

        if in_string {
            let ch = input[i..].chars().next().unwrap_or('\0');
            let len = ch.len_utf8();
            if ch == '\\' && i + 1 < bytes.len() {
                let next_ch = input[i + 1..].chars().next().unwrap_or('\0');
                out.push(ch);
                out.push(next_ch);
                i += 1 + next_ch.len_utf8();
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            out.push(ch);
            i += len;
            continue;
        }

        // Preserve raw backtick spans verbatim so `https://...` or `a // b` are not truncated.
        if bytes[i] == b'`' {
            let end = skip_backtick_raw(input, i);
            out.push_str(&input[i..end]);
            i = end;
            continue;
        }

        if bytes[i] == b'(' {
            let in_code_parens = delim_stack.last() == Some(&b'(');
            let marker = if is_typst_code_paren_start(input, i, in_code_parens) {
                b'('
            } else {
                b'p'
            };
            delim_stack.push(marker);
            out.push('(');
            i += 1;
        } else if bytes[i] == b'[' {
            delim_stack.push(b'[');
            out.push('[');
            i += 1;
        } else if bytes[i] == b')' {
            if matches!(delim_stack.last(), Some(&b'(' | &b'p')) {
                delim_stack.pop();
            }
            out.push(')');
            i += 1;
        } else if bytes[i] == b']' {
            if delim_stack.last() == Some(&b'[') {
                delim_stack.pop();
            }
            out.push(']');
            i += 1;
        } else if bytes[i] == b'"' {
            // Only enter string mode in Typst code contexts (`(...)`, `= "..."`, `import "..."`),
            // never inside `[...]` content blocks or immediately after an alphanumeric byte (`5"`).
            let in_code_parens = delim_stack.last() == Some(&b'(');
            if is_typst_code_string_start(input, i, in_code_parens)
                && has_closing_quote_on_line(input, i)
            {
                in_string = true;
            }
            out.push('"');
            i += 1;
        } else if i + 1 < bytes.len()
            && bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && !(i > 0 && bytes[i - 1] == b':')
        {
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(' ');
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            block_depth = 1;
            out.push_str("  ");
            i += 2;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

/// Returns `true` when `(` at `paren_pos` opens a Typst code-mode group or call
/// (e.g., `#text(...)`, `#(...)`, `= (...)`, or nested inside code parens), rather than
/// prose parentheses such as `(e.g., "accuracy = #res(\"key\")")`.
fn is_typst_code_paren_start(input: &str, paren_pos: usize, in_code_parens: bool) -> bool {
    if in_code_parens {
        return true;
    }
    if paren_pos > 0 {
        let prev = input.as_bytes()[paren_pos - 1];
        if prev == b'#' || is_typst_ident_byte(prev) {
            return true;
        }
    }
    let before = input[..paren_pos].trim_end_matches([' ', '\t']);
    before.ends_with('=')
}

fn is_typst_code_string_start(input: &str, quote_pos: usize, in_code_parens: bool) -> bool {
    if quote_pos > 0 && input.as_bytes()[quote_pos - 1].is_ascii_alphanumeric() {
        return false;
    }
    if in_code_parens {
        return true;
    }
    let before = input[..quote_pos].trim_end_matches([' ', '\t']);
    if before.ends_with('=') {
        return true;
    }
    for kw in ["import", "include"] {
        if let Some(prefix) = before.strip_suffix(kw) {
            let boundary = prefix
                .as_bytes()
                .last()
                .is_none_or(|&b| !is_typst_ident_byte(b));
            if boundary {
                return true;
            }
        }
    }
    false
}

fn has_closing_quote_on_line(s: &str, open_quote: usize) -> bool {
    let mut escape = false;
    for ch in s[open_quote + 1..].chars() {
        if ch == '\n' {
            return false;
        }
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' {
            escape = true;
            continue;
        }
        if ch == '"' {
            return true;
        }
    }
    false
}

fn parse_defined_latex_keys(path: &Path) -> Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    if !path.is_file() {
        return Ok(keys);
    }
    let raw = fs::read_to_string(path).map_err(|e| PaperlinkError::io(path, e))?;
    let stripped = strip_latex_comments(&raw);
    let mut pos = 0usize;
    while let Some(rel) = stripped[pos..].find(r"\defres{") {
        let start = pos + rel + r"\defres{".len();
        if let Some(end_rel) = stripped[start..].find('}') {
            let key = stripped[start..start + end_rel].trim();
            if !key.is_empty() {
                keys.insert(key.to_owned());
            }
            pos = start + end_rel + 1;
        } else {
            break;
        }
    }
    Ok(keys)
}

fn parse_defined_typst_keys(path: &Path) -> Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    if !path.is_file() {
        return Ok(keys);
    }
    let raw = fs::read_to_string(path).map_err(|e| PaperlinkError::io(path, e))?;
    let stripped = strip_typst_comments(&raw);

    let Some(let_pos) = stripped.find("#let results") else {
        return Ok(keys);
    };
    let after_let = &stripped[let_pos..];
    let Some(open_paren) = after_let.find('(') else {
        return Ok(keys);
    };
    let body = extract_balanced_parens(&after_let[open_paren..]).unwrap_or("");
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == ":" {
            continue;
        }
        if let Some((raw_key, _)) = trimmed.split_once(':') {
            let k = raw_key.trim();
            if let Some(quoted) = k.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                if !quoted.is_empty() {
                    keys.insert(unescape_typst_key(quoted));
                }
            } else if !k.is_empty() {
                keys.insert(k.to_owned());
            }
        }
    }

    Ok(keys)
}

fn extract_balanced_parens(s: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape = false;
    let mut start = None;

    for (idx, ch) in s.char_indices() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => {
                if depth == 0 {
                    start = Some(idx + 1);
                }
                depth += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return start.map(|st| &s[st..idx]);
                }
            }
            _ => {}
        }
    }
    None
}

fn unescape_typst_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                match next {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Extract `(line_number, key)` pairs for every `\res{<key>}` call in comment-stripped LaTeX.
#[must_use]
pub fn extract_latex_res_calls(stripped: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let bytes = stripped.as_bytes();
    let mut i = 0usize;

    while let Some(rel) = stripped[i..].find(r"\res{") {
        let cmd_start = i + rel;
        // Count total backslashes ending at `cmd_start`: an even count before `cmd_start`
        // means this `\` actually introduces `\res{` rather than being the second `\` of `\\res{`.
        let preceding_bs = count_preceding_backslashes(bytes, cmd_start);
        let key_start = cmd_start + r"\res{".len();
        if preceding_bs % 2 == 0 {
            if let Some(end_rel) = stripped[key_start..].find('}') {
                let key = stripped[key_start..key_start + end_rel].trim();
                if !key.is_empty() && !key.contains('#') {
                    let line = line_number_at(stripped, cmd_start);
                    out.push((line, key.to_owned()));
                }
                i = key_start + end_rel + 1;
                continue;
            }
        }
        i = key_start;
    }

    out
}

fn extract_latex_asset_refs(stripped: &str) -> Vec<(usize, AssetRefKind, String)> {
    let mut out = Vec::new();
    let bytes = stripped.as_bytes();

    // 1. `\includegraphics[...]{path}`
    let mut i = 0usize;
    while let Some(rel) = stripped[i..].find(r"\includegraphics") {
        let cmd_start = i + rel;
        let after_cmd = cmd_start + r"\includegraphics".len();
        if count_preceding_backslashes(bytes, cmd_start) % 2 == 0
            && !next_is_ascii_alpha(bytes, after_cmd)
        {
            if let Some((arg, next_pos)) = parse_latex_opt_and_braced_arg(stripped, after_cmd) {
                out.push((
                    line_number_at(stripped, cmd_start),
                    AssetRefKind::IncludeGraphics,
                    arg,
                ));
                i = next_pos;
                continue;
            }
        }
        i = after_cmd;
    }

    // 2. `\input{path}` and `\include{path}`
    scan_latex_braced_cmd(stripped, r"\input", AssetRefKind::LatexInput, &mut out);
    scan_latex_braced_cmd(stripped, r"\include", AssetRefKind::LatexInput, &mut out);

    out.sort_by_key(|item| item.0);
    out
}

fn scan_latex_braced_cmd(
    stripped: &str,
    cmd: &str,
    kind: AssetRefKind,
    out: &mut Vec<(usize, AssetRefKind, String)>,
) {
    let bytes = stripped.as_bytes();
    let mut j = 0usize;
    while let Some(rel) = stripped[j..].find(cmd) {
        let cmd_start = j + rel;
        let after_cmd = cmd_start + cmd.len();
        if count_preceding_backslashes(bytes, cmd_start) % 2 == 0
            && !next_is_ascii_alpha(bytes, after_cmd)
        {
            if let Some((arg, next_pos)) = parse_latex_braced_arg(stripped, after_cmd) {
                out.push((line_number_at(stripped, cmd_start), kind, arg));
                j = next_pos;
                continue;
            }
        }
        j = after_cmd;
    }
}

fn parse_latex_opt_and_braced_arg(s: &str, start: usize) -> Option<(String, usize)> {
    let mut pos = skip_ws(s, start);
    if s[pos..].starts_with('[') {
        let mut bracket_depth = 0usize;
        let mut brace_depth = 0usize;
        for (rel, ch) in s[pos..].char_indices() {
            match ch {
                '{' => brace_depth += 1,
                '}' => brace_depth = brace_depth.saturating_sub(1),
                '[' if brace_depth == 0 => bracket_depth += 1,
                ']' if brace_depth == 0 => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    if bracket_depth == 0 {
                        pos += rel + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    parse_latex_braced_arg(s, pos)
}

fn parse_latex_braced_arg(s: &str, start: usize) -> Option<(String, usize)> {
    let pos = skip_ws(s, start);
    if !s[pos..].starts_with('{') {
        return None;
    }
    let content_start = pos + 1;
    let end_rel = s[content_start..].find('}')?;
    let arg = s[content_start..content_start + end_rel].trim().to_owned();
    Some((arg, content_start + end_rel + 1))
}

/// Extract `(line_number, key)` pairs for `res("key")`, `results.at("key")`, and `results.<ident>`
/// from comment-stripped Typst code, ignoring occurrences inside string literals or raw backticks.
#[must_use]
pub fn extract_typst_res_calls(stripped: &str) -> Vec<(usize, String)> {
    scan_typst_refs(stripped).keys
}

fn extract_typst_asset_refs(stripped: &str) -> Vec<(usize, String)> {
    scan_typst_refs(stripped).assets
}

struct TypstScanResult {
    keys: Vec<(usize, String)>,
    assets: Vec<(usize, String)>,
}

/// Single-pass O(n) Typst scanner returning metric keys and asset paths while
/// respecting code string literals, prose smart quotes, and raw backtick blocks.
fn scan_typst_refs(stripped: &str) -> TypstScanResult {
    let mut keys = Vec::new();
    let mut assets = Vec::new();
    let bytes = stripped.as_bytes();
    let mut delim_stack: Vec<u8> = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        // Skip raw inline/block code delimited by backticks.
        if bytes[i] == b'`' {
            i = skip_backtick_raw(stripped, i);
            continue;
        }

        if bytes[i] == b'(' {
            let in_code_parens = delim_stack.last() == Some(&b'(');
            let marker = if is_typst_code_paren_start(stripped, i, in_code_parens) {
                b'('
            } else {
                b'p'
            };
            delim_stack.push(marker);
            i += 1;
            continue;
        }
        if bytes[i] == b'[' {
            delim_stack.push(b'[');
            i += 1;
            continue;
        }
        if bytes[i] == b')' {
            if matches!(delim_stack.last(), Some(&b'(' | &b'p')) {
                delim_stack.pop();
            }
            i += 1;
            continue;
        }
        if bytes[i] == b']' {
            if delim_stack.last() == Some(&b'[') {
                delim_stack.pop();
            }
            i += 1;
            continue;
        }

        // Skip generic Typst code string literals so `#let s = "results.fake"` produces no false positives,
        // while prose quotes (`"AUROC = #res(\"key\")"`) and inch marks (`5"`) remain scanned.
        if bytes[i] == b'"' {
            let in_code_parens = delim_stack.last() == Some(&b'(');
            if is_typst_code_string_start(stripped, i, in_code_parens)
                && has_closing_quote_on_line(stripped, i)
            {
                if let Some((_, next_pos)) = parse_first_quoted_arg(stripped, i) {
                    i = next_pos;
                    continue;
                }
            }
            i += 1;
            continue;
        }

        let boundary_ok = i == 0 || !is_typst_ident_byte(bytes[i - 1]);
        if boundary_ok {
            let rest = &stripped[i..];

            // Consume `#import "..."` and `#include "..."` before checking `results.` so
            // paths like `"generated/results.typ"` are recorded as assets, not keys.
            let mut matched_directive = false;
            for kw in ["import", "include"] {
                if rest.starts_with(kw) {
                    let after = i + kw.len();
                    if after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        if let Some((path, next_pos)) = parse_first_quoted_arg(stripped, after) {
                            assets.push((line_number_at(stripped, i), path));
                            i = next_pos;
                            matched_directive = true;
                            break;
                        }
                    }
                }
            }
            if matched_directive {
                continue;
            }
            if rest.starts_with("image(") {
                if let Some((path, next_pos)) = parse_first_quoted_arg(stripped, i + "image(".len())
                {
                    assets.push((line_number_at(stripped, i), path));
                    delim_stack.push(b'(');
                    i = next_pos;
                    continue;
                }
            }
            if rest.starts_with("res(") {
                if let Some((key, next_pos)) = parse_quoted_call_arg(stripped, i + "res(".len()) {
                    keys.push((line_number_at(stripped, i), key));
                    i = next_pos;
                    continue;
                }
            }
            if rest.starts_with("results.") {
                let preceded_by_path_sep = i > 0 && matches!(bytes[i - 1], b'/' | b'\\');
                let after_dot = i + "results.".len();
                if !preceded_by_path_sep {
                    if stripped[after_dot..].starts_with("at(") {
                        if let Some((key, next_pos)) =
                            parse_quoted_call_arg(stripped, after_dot + "at(".len())
                        {
                            keys.push((line_number_at(stripped, i), key));
                            i = next_pos;
                            continue;
                        }
                    }
                    let ident_end = scan_typst_ident(stripped, after_dot);
                    let ident = &stripped[after_dot..ident_end];
                    let followed_by_quote = ident_end < bytes.len() && bytes[ident_end] == b'"';
                    let after_ws = skip_ws(stripped, ident_end);
                    let is_method_call = stripped[after_ws..].starts_with('(')
                        && TYPST_DICT_METHODS.contains(&ident);
                    if !ident.is_empty() && !is_method_call && !followed_by_quote {
                        keys.push((line_number_at(stripped, i), ident.to_owned()));
                        i = ident_end;
                        continue;
                    }
                }
            }
        }

        let ch_len = stripped[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    TypstScanResult { keys, assets }
}

fn skip_backtick_raw(s: &str, tick_pos: usize) -> usize {
    let bytes = s.as_bytes();
    let mut count = 0usize;
    while tick_pos + count < bytes.len() && bytes[tick_pos + count] == b'`' {
        count += 1;
    }
    let delim = &s[tick_pos..tick_pos + count];
    let search_start = tick_pos + count;
    if let Some(rel) = s[search_start..].find(delim) {
        search_start + rel + count
    } else {
        search_start
    }
}

fn parse_quoted_call_arg(s: &str, start: usize) -> Option<(String, usize)> {
    let (val, after_str) = parse_first_quoted_arg(s, start)?;
    let after_ws = skip_ws(s, after_str);
    if s[after_ws..].starts_with(')') {
        Some((val, after_ws + 1))
    } else {
        None
    }
}

fn parse_first_quoted_arg(s: &str, start: usize) -> Option<(String, usize)> {
    let pos = skip_ws(s, start);
    if !s[pos..].starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut escape = false;
    for (rel, ch) in s[pos + 1..].char_indices() {
        if escape {
            match ch {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            }
            escape = false;
            continue;
        }
        if ch == '\\' {
            escape = true;
            continue;
        }
        if ch == '"' {
            return Some((out, pos + 1 + rel + 1));
        }
        out.push(ch);
    }
    None
}

fn scan_typst_ident(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() && is_typst_ident_byte(bytes[i]) {
        i += 1;
    }
    i
}

fn is_typst_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn count_preceding_backslashes(bytes: &[u8], pos: usize) -> usize {
    let mut count = 0usize;
    let mut idx = pos;
    while idx > 0 && bytes[idx - 1] == b'\\' {
        count += 1;
        idx -= 1;
    }
    count
}

fn next_is_ascii_alpha(bytes: &[u8], pos: usize) -> bool {
    bytes.get(pos).is_some_and(u8::is_ascii_alphabetic)
}

fn skip_ws(s: &str, mut pos: usize) -> usize {
    while let Some(ch) = s[pos..].chars().next() {
        if ch.is_whitespace() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    pos
}

fn line_number_at(s: &str, byte_offset: usize) -> usize {
    s[..byte_offset].bytes().filter(|&b| b == b'\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_latex_comments_respecting_escaped_percent() {
        let src = r#"
Accuracy is 94\% and \res{real_key}. % \res{commented_key}
Line break \\% \res{also_commented}
"#;
        let stripped = strip_latex_comments(src);
        let calls = extract_latex_res_calls(&stripped);
        assert_eq!(calls, vec![(2, "real_key".to_owned())]);
    }

    #[test]
    fn strips_typst_comments_preserving_strings_and_extracts_refs() {
        let src = r#"
// res("line_commented")
/* block /* nested */ res("block_commented") */
#let url = "https://example.org"
Accuracy is #res("train_acc") and #results.at("test_auroc") and #results.n_samples.
#image("generated/figures/fig_roc.pdf", width: 80%)
"#;
        let stripped = strip_typst_comments(src);
        assert!(stripped.contains("https://example.org"));
        let keys: Vec<String> = extract_typst_res_calls(&stripped)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        assert_eq!(keys, vec!["train_acc", "test_auroc", "n_samples"]);

        let assets = extract_typst_asset_refs(&stripped);
        assert_eq!(
            assets,
            vec![(6, "generated/figures/fig_roc.pdf".to_owned())]
        );
    }

    #[test]
    fn scans_typst_refs_inside_prose_quotes_and_after_inch_marks() {
        let src = r#"
#import "generated/results.typ": results, res
A 5" screen shows "AUROC = #res("test_auroc")" and #results.n_samples. // #res("commented_after_inch")
// #res("next_line_commented")
See `https://example.org` and `a // b` with #res("after_raw").
(5" screen) // #res("commented_after_paren_inch")
#figure(image("generated/figures/f.pdf"), caption: [5" screen // #res("commented_in_caption")])
"#;
        let stripped = strip_typst_comments(src);
        let keys: Vec<String> = extract_typst_res_calls(&stripped)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        assert_eq!(keys, vec!["test_auroc", "n_samples", "after_raw"]);
    }

    #[test]
    fn typst_scanner_skips_code_strings_and_handles_include_and_relative_paths() {
        let src = r#"
#let note = "ignore results.fake and res(\"fake\")"
#text("also ignore results.in_arg")
#let items = ("ignore results.in_array", "ok")
In prose (e.g., "accuracy = #res("prose_paren_key")") and #box(res("box_key")).
#include "../generated/tables/tab_main.typ"
#image("/generated/figures/fig_roc.pdf")
Real: #res("real_key")
"#;
        let stripped = strip_typst_comments(src);
        let keys: Vec<String> = extract_typst_res_calls(&stripped)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        assert_eq!(keys, vec!["prose_paren_key", "box_key", "real_key"]);

        let assets: Vec<String> = extract_typst_asset_refs(&stripped)
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        assert_eq!(
            assets,
            vec![
                "../generated/tables/tab_main.typ",
                "/generated/figures/fig_roc.pdf"
            ]
        );

        assert_eq!(
            resolve_typst_asset_path("chapters/results.typ", "../generated/tables/tab_main.typ"),
            Some("generated/tables/tab_main.typ".to_owned())
        );
        assert_eq!(
            resolve_typst_asset_path("chapters/results.typ", "/generated/figures/fig_roc.pdf"),
            Some("generated/figures/fig_roc.pdf".to_owned())
        );
        assert_eq!(resolve_typst_asset_path("main.typ", "../outside.pdf"), None);

        let latex_refs = extract_latex_asset_refs(r"\include{generated/tables/tab_main}");
        assert_eq!(
            latex_refs,
            vec![(
                1,
                AssetRefKind::LatexInput,
                "generated/tables/tab_main".to_owned()
            )]
        );
    }
}
