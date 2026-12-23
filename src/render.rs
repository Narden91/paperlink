//! Deterministic LaTeX and Typst macro rendering with single-pass character escaping.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::config::{MetricFormatRule, SyncConfig};
use crate::git::GitMetadata;
use crate::hash::sha256_bytes;
use crate::metrics::{FormattedScalar, MetricEntry, MetricValue, format_scalar};

/// One rendered metrics artifact (`results.tex` or `results.typ`) with its SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedMetricFile {
    /// Destination path relative to `output.dir`, using `/` separators.
    pub dest_slash: String,
    /// Deterministic UTF-8 bytes with `\n` line endings.
    pub bytes: Vec<u8>,
    /// Lowercase hex SHA-256 digest of `bytes`.
    pub sha256: String,
}

/// Render every configured metric output (`latex`, `typst`, or `both`) in deterministic order.
#[must_use]
pub fn render_configured_metrics(
    cfg: &SyncConfig,
    entries: &BTreeMap<String, MetricEntry>,
    paperlink_version: &str,
    git: Option<&GitMetadata>,
) -> Vec<RenderedMetricFile> {
    let mut outputs = Vec::new();
    if cfg.output.target.includes_latex() {
        let bytes = render_latex(entries, &cfg.metrics.format, paperlink_version, git).into_bytes();
        let sha256 = sha256_bytes(&bytes);
        outputs.push(RenderedMetricFile {
            dest_slash: cfg.metrics.latex_file.clone(),
            bytes,
            sha256,
        });
    }
    if cfg.output.target.includes_typst() {
        let bytes = render_typst(entries, &cfg.metrics.format, paperlink_version, git).into_bytes();
        let sha256 = sha256_bytes(&bytes);
        outputs.push(RenderedMetricFile {
            dest_slash: cfg.metrics.typst_file.clone(),
            bytes,
            sha256,
        });
    }
    outputs
}

/// Escape LaTeX special characters in a single pass over `s.chars()`.
///
/// Normalizes line breaks (`\r\n`, `\n`, `\r`) to single spaces so string metrics
/// cannot inject `\r\n` line endings or blank-line TeX `\par` breaks inside `\defres`.
#[must_use]
pub fn escape_latex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_cr = false;
    for ch in s.chars() {
        if prev_cr && ch == '\n' {
            prev_cr = false;
            continue;
        }
        prev_cr = false;
        match ch {
            '\\' => out.push_str(r"\textbackslash{}"),
            '{' => out.push_str(r"\{"),
            '}' => out.push_str(r"\}"),
            '#' => out.push_str(r"\#"),
            '$' => out.push_str(r"\$"),
            '%' => out.push_str(r"\%"),
            '&' => out.push_str(r"\&"),
            '_' => out.push_str(r"\_"),
            '~' => out.push_str(r"\textasciitilde{}"),
            '^' => out.push_str(r"\textasciicircum{}"),
            '\r' => {
                prev_cr = true;
                out.push(' ');
            }
            '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// Escape special characters inside a Typst double-quoted string literal in a single pass.
#[must_use]
pub fn escape_typst(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            other => out.push(other),
        }
    }
    out
}

/// Format a single metric value for LaTeX macro expansion.
#[must_use]
pub fn format_for_latex(value: &MetricValue, rule: Option<&MetricFormatRule>) -> String {
    match format_scalar(value, rule) {
        FormattedScalar::Plain { text, raw } => {
            if raw {
                normalize_lf(&text)
            } else {
                escape_latex(&text)
            }
        }
        FormattedScalar::Percent { body, raw } => {
            let escaped = if raw {
                normalize_lf(&body)
            } else {
                escape_latex(&body)
            };
            format!(r"{escaped}\%")
        }
        FormattedScalar::Scientific {
            mantissa,
            exponent,
            percent,
        } => {
            if percent {
                format!(r"\ensuremath{{{mantissa} \times 10^{{{exponent}}}}}\%")
            } else {
                format!(r"\ensuremath{{{mantissa} \times 10^{{{exponent}}}}}")
            }
        }
    }
}

/// Format a single metric value for a Typst string literal (returns the unquoted escaped content).
#[must_use]
pub fn format_for_typst(value: &MetricValue, rule: Option<&MetricFormatRule>) -> String {
    match format_scalar(value, rule) {
        FormattedScalar::Plain { text, .. } => escape_typst(&text),
        FormattedScalar::Percent { body, .. } => format!("{}%", escape_typst(&body)),
        FormattedScalar::Scientific {
            mantissa,
            exponent,
            percent,
        } => {
            if percent {
                format!("{mantissa}e{exponent}%")
            } else {
                format!("{mantissa}e{exponent}")
            }
        }
    }
}

fn normalize_lf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Render `generated/results.tex` deterministically with `\n` line endings.
#[must_use]
pub fn render_latex(
    entries: &BTreeMap<String, MetricEntry>,
    format_rules: &BTreeMap<String, MetricFormatRule>,
    paperlink_version: &str,
    git: Option<&GitMetadata>,
) -> String {
    let commit_line = commit_header_value(git);
    let mut out = String::with_capacity(128 + entries.len() * 40);
    let _ = writeln!(
        out,
        "% Auto-generated by paperlink {paperlink_version} — do not edit manually."
    );
    let _ = writeln!(out, "% Source commit: {commit_line}");

    for (key, entry) in entries {
        let formatted = format_for_latex(&entry.value, format_rules.get(key));
        let _ = writeln!(out, r"\defres{{{key}}}{{{formatted}}}");
    }

    out
}

/// Render `generated/results.typ` deterministically with `\n` line endings.
#[must_use]
pub fn render_typst(
    entries: &BTreeMap<String, MetricEntry>,
    format_rules: &BTreeMap<String, MetricFormatRule>,
    paperlink_version: &str,
    git: Option<&GitMetadata>,
) -> String {
    let commit_line = commit_header_value(git);
    let mut out = String::with_capacity(256 + entries.len() * 40);
    let _ = writeln!(
        out,
        "// Auto-generated by paperlink {paperlink_version} — do not edit manually."
    );
    let _ = writeln!(out, "// Source commit: {commit_line}");

    if entries.is_empty() {
        out.push_str("#let results = (:)\n");
    } else {
        out.push_str("#let results = (\n");
        for (key, entry) in entries {
            let formatted = format_for_typst(&entry.value, format_rules.get(key));
            let dict_key = format_typst_dict_key(key);
            let _ = writeln!(out, "  {dict_key}: \"{formatted}\",");
        }
        out.push_str(")\n");
    }

    out.push_str(
        "\n#let res(key) = {\n  if key in results {\n    results.at(key)\n  } else {\n    strong(\"[MISSING: \" + key + \"]\")\n  }\n}\n",
    );

    out
}

fn commit_header_value(git: Option<&GitMetadata>) -> String {
    match git {
        Some(meta) => meta.header_label(),
        None => "unknown (not a git repo)".to_owned(),
    }
}

fn format_typst_dict_key(key: &str) -> String {
    let mut chars = key.chars();
    let is_ident = match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {
            chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        }
        _ => false,
    };
    if is_ident {
        key.to_owned()
    } else {
        format!("\"{}\"", escape_typst(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_all_latex_special_chars_in_single_pass() {
        let input = r"\{}#$%&_~^";
        let expected = r"\textbackslash{}\{\}\#\$\%\&\_\textasciitilde{}\textasciicircum{}";
        assert_eq!(escape_latex(input), expected);
    }

    #[test]
    fn escapes_typst_string_literals() {
        assert_eq!(escape_typst("a\\b\"c\nd\re\tf"), r#"a\\b\"c\nd\re\tf"#);
    }

    #[test]
    fn renders_deterministic_latex_and_typst_matching_spec() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "test_auroc".to_owned(),
            MetricEntry {
                value: MetricValue::Float(0.9142),
                source: "m.json".to_owned(),
            },
        );
        entries.insert(
            "n_samples".to_owned(),
            MetricEntry {
                value: MetricValue::Int(12_400),
                source: "m.json".to_owned(),
            },
        );
        entries.insert(
            "train_accuracy".to_owned(),
            MetricEntry {
                value: MetricValue::Float(0.9421),
                source: "m.json".to_owned(),
            },
        );
        entries.insert(
            "p_value".to_owned(),
            MetricEntry {
                value: MetricValue::Float(0.00023),
                source: "m.json".to_owned(),
            },
        );
        entries.insert(
            "raw_formula".to_owned(),
            MetricEntry {
                value: MetricValue::Text(r"$\alpha_1$".to_owned()),
                source: "m.json".to_owned(),
            },
        );

        let mut rules = BTreeMap::new();
        rules.insert(
            "test_auroc".to_owned(),
            MetricFormatRule {
                decimals: Some(3),
                ..Default::default()
            },
        );
        rules.insert(
            "n_samples".to_owned(),
            MetricFormatRule {
                thousands: Some(",".to_owned()),
                ..Default::default()
            },
        );
        rules.insert(
            "train_accuracy".to_owned(),
            MetricFormatRule {
                percent: true,
                decimals: Some(1),
                ..Default::default()
            },
        );
        rules.insert(
            "p_value".to_owned(),
            MetricFormatRule {
                scientific: true,
                decimals: Some(1),
                ..Default::default()
            },
        );
        rules.insert(
            "raw_formula".to_owned(),
            MetricFormatRule {
                raw: true,
                ..Default::default()
            },
        );

        let git = GitMetadata {
            commit: Some("a1b2c3d4e5f6789012345678901234567890abcd".to_owned()),
            branch: Some("main".to_owned()),
            dirty: false,
            remote_url: None,
        };

        let tex = render_latex(&entries, &rules, "0.1.0", Some(&git));
        assert!(tex.contains("% Source commit: a1b2c3d4 (clean)\n"));
        assert!(tex.contains(r"\defres{n_samples}{12,400}"));
        assert!(tex.contains(r"\defres{p_value}{\ensuremath{2.3 \times 10^{-4}}}"));
        assert!(tex.contains(r"\defres{raw_formula}{$\alpha_1$}"));
        assert!(tex.contains(r"\defres{test_auroc}{0.914}"));
        assert!(tex.contains(r"\defres{train_accuracy}{94.2\%}"));
        assert!(!tex.contains('\r'));

        let typ = render_typst(&entries, &rules, "0.1.0", Some(&git));
        assert!(typ.contains("// Source commit: a1b2c3d4 (clean)\n"));
        assert!(typ.contains("  n_samples: \"12,400\",\n"));
        assert!(typ.contains("  p_value: \"2.3e-4\",\n"));
        assert!(typ.contains("  test_auroc: \"0.914\",\n"));
        assert!(typ.contains("  train_accuracy: \"94.2%\",\n"));
        assert!(typ.contains("#let res(key) = {"));
    }

    #[test]
    fn quotes_dotted_typst_keys_and_uses_empty_dict_when_no_metrics() {
        let empty = BTreeMap::new();
        let rules = BTreeMap::new();
        let typ_empty = render_typst(&empty, &rules, "0.1.0", None);
        assert!(typ_empty.contains("#let results = (:)"));

        let mut dotted = BTreeMap::new();
        dotted.insert(
            "v1.0_auc".to_owned(),
            MetricEntry {
                value: MetricValue::Float(0.9),
                source: "m.json".to_owned(),
            },
        );
        let typ_dotted = render_typst(&dotted, &rules, "0.1.0", None);
        assert!(typ_dotted.contains("  \"v1.0_auc\": \"0.9\","));
    }

    #[test]
    fn normalizes_crlf_and_blank_lines_in_latex_string_metrics() {
        let escaped = escape_latex("line1\r\n\r\nline2\n50%");
        assert!(!escaped.contains('\r'));
        assert!(!escaped.contains('\n'));
        assert_eq!(escaped, r"line1  line2 50\%");

        let raw_rule = MetricFormatRule {
            raw: true,
            ..Default::default()
        };
        let raw_tex = format_for_latex(&MetricValue::Text("a\r\nb\rc".to_owned()), Some(&raw_rule));
        assert!(!raw_tex.contains('\r'));
        assert_eq!(raw_tex, "a\nb\nc");

        let sci_pct = MetricFormatRule {
            scientific: true,
            percent: true,
            decimals: Some(1),
            ..Default::default()
        };
        assert_eq!(
            format_for_latex(&MetricValue::Float(0.00023), Some(&sci_pct)),
            r"\ensuremath{2.3 \times 10^{-2}}\%"
        );
        assert_eq!(
            format_for_typst(&MetricValue::Float(0.00023), Some(&sci_pct)),
            "2.3e-2%"
        );
    }
}
