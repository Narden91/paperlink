//! Metric loading (JSON, TOML, CSV), key flattening/validation, and numeric formatting.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::config::{
    CsvTableRule, MetricFormatRule, MetricsConfig, path_to_slash_string, validate_relative_path,
    validate_source_within,
};
use crate::error::{PaperlinkError, Result};
use crate::hash::sha256_file;
use crate::manifest::MetricsSourceDigest;

/// Scalar metric value extracted from JSON, TOML, or CSV.
#[derive(Debug, Clone, PartialEq)]
pub enum MetricValue {
    /// Signed integer value.
    Int(i64),
    /// Unsigned integer value (exceeding `i64::MAX`).
    Uint(u64),
    /// Finite floating-point value.
    Float(f64),
    /// Boolean value.
    Bool(bool),
    /// Plain string value.
    Text(String),
}

impl MetricValue {
    /// Convert numeric variants to `f64`, returning `None` for non-numeric values.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Int(v) => Some(v as f64),
            Self::Uint(v) => Some(v as f64),
            Self::Float(v) => Some(v),
            Self::Bool(_) | Self::Text(_) => None,
        }
    }
}

/// Flattened metric entry together with the source path that defined it.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricEntry {
    /// Scalar value.
    pub value: MetricValue,
    /// Relative source path (using `/` separators) that provided this key.
    pub source: String,
}

/// Result of loading all declared metric sources and CSV tables.
#[derive(Debug, Clone)]
pub struct LoadedMetrics {
    /// Sorted map of validated flattened keys to values.
    pub entries: BTreeMap<String, MetricEntry>,
    /// Sorted SHA-256 digests of every unique metric input file.
    pub sources: Vec<MetricsSourceDigest>,
}

/// Validate a flattened metric key: ASCII alphanumeric plus `_`, `-`, `.`.
pub fn validate_metric_key(key: &str) -> Result<()> {
    if key.is_empty() {
        return Err(PaperlinkError::InvalidMetricKey {
            key: key.to_owned(),
            reason: "metric key must not be empty".to_owned(),
        });
    }
    if let Some(bad) = key
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
    {
        return Err(PaperlinkError::InvalidMetricKey {
            key: key.to_owned(),
            reason: format!(
                "disallowed character `{}` (allowed: ASCII alphanumeric, `_`, `-`, `.`)",
                bad.escape_debug()
            ),
        });
    }
    Ok(())
}

/// Load, flatten, validate, and deduplicate all metrics configured in `cfg`.
pub fn load_metrics(canonical_code_dir: &Path, cfg: &MetricsConfig) -> Result<LoadedMetrics> {
    let mut entries: BTreeMap<String, MetricEntry> = BTreeMap::new();
    let mut source_digests: BTreeMap<String, String> = BTreeMap::new();

    for source_str in &cfg.sources {
        let rel = validate_relative_path(Path::new(source_str))?;
        let candidate = canonical_code_dir.join(&rel);
        let canonical_src = validate_source_within(canonical_code_dir, &candidate)?;
        if !canonical_src.is_file() {
            return Err(PaperlinkError::MissingSource { path: candidate });
        }
        let source_slash = path_to_slash_string(&rel);

        if !source_digests.contains_key(&source_slash) {
            let (digest, _) = sha256_file(&canonical_src)?;
            source_digests.insert(source_slash.clone(), digest);
        }

        let ext = rel
            .extension()
            .or_else(|| canonical_src.extension())
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        match ext.as_str() {
            "json" => load_json_metrics(
                &canonical_src,
                &source_slash,
                &cfg.key_separator,
                &mut entries,
            )?,
            "toml" => load_toml_metrics(
                &canonical_src,
                &source_slash,
                &cfg.key_separator,
                &mut entries,
            )?,
            "csv" => load_kv_csv_metrics(&canonical_src, &source_slash, &mut entries)?,
            other => {
                return Err(PaperlinkError::MetricParse {
                    path: canonical_src,
                    message: format!(
                        "unsupported metric file extension `.{other}` (expected .json, .toml, or .csv)"
                    ),
                });
            }
        }
    }

    for rule in &cfg.csv_tables {
        load_csv_table_rule(
            canonical_code_dir,
            rule,
            &cfg.key_separator,
            &mut entries,
            &mut source_digests,
        )?;
    }

    let sources = source_digests
        .into_iter()
        .map(|(source, sha256)| MetricsSourceDigest { source, sha256 })
        .collect();

    Ok(LoadedMetrics { entries, sources })
}

fn insert_metric(
    entries: &mut BTreeMap<String, MetricEntry>,
    key: String,
    value: MetricValue,
    source: &str,
) -> Result<()> {
    validate_metric_key(&key)?;
    if let Some(existing) = entries.get(&key) {
        return Err(PaperlinkError::DuplicateMetricKey {
            key,
            first_source: existing.source.clone(),
            second_source: source.to_owned(),
        });
    }
    entries.insert(
        key,
        MetricEntry {
            value,
            source: source.to_owned(),
        },
    );
    Ok(())
}

fn join_key(prefix: &str, part: &str, sep: &str) -> String {
    if prefix.is_empty() {
        part.to_owned()
    } else {
        format!("{prefix}{sep}{part}")
    }
}

fn load_json_metrics(
    path: &Path,
    source_label: &str,
    sep: &str,
    entries: &mut BTreeMap<String, MetricEntry>,
) -> Result<()> {
    let raw = fs::read_to_string(path).map_err(|e| PaperlinkError::io(path, e))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| PaperlinkError::MetricParse {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;

    let serde_json::Value::Object(map) = parsed else {
        return Err(PaperlinkError::MetricParse {
            path: path.to_path_buf(),
            message: "top-level JSON value must be an object".to_owned(),
        });
    };

    for (k, v) in map {
        flatten_json_value(&k, v, sep, path, source_label, entries)?;
    }
    Ok(())
}

fn flatten_json_value(
    prefix: &str,
    value: serde_json::Value,
    sep: &str,
    path: &Path,
    source_label: &str,
    entries: &mut BTreeMap<String, MetricEntry>,
) -> Result<()> {
    match value {
        serde_json::Value::Null => Ok(()),
        serde_json::Value::Bool(b) => insert_metric(
            entries,
            prefix.to_owned(),
            MetricValue::Bool(b),
            source_label,
        ),
        serde_json::Value::Number(num) => {
            let mv = if let Some(i) = num.as_i64() {
                MetricValue::Int(i)
            } else if let Some(u) = num.as_u64() {
                MetricValue::Uint(u)
            } else if let Some(f) = num.as_f64() {
                if !f.is_finite() {
                    return Err(PaperlinkError::MetricParse {
                        path: path.to_path_buf(),
                        message: format!("non-finite number for key `{prefix}`"),
                    });
                }
                MetricValue::Float(f)
            } else {
                return Err(PaperlinkError::MetricParse {
                    path: path.to_path_buf(),
                    message: format!("unrepresentable JSON number for key `{prefix}`"),
                });
            };
            insert_metric(entries, prefix.to_owned(), mv, source_label)
        }
        serde_json::Value::String(s) => insert_metric(
            entries,
            prefix.to_owned(),
            MetricValue::Text(s),
            source_label,
        ),
        serde_json::Value::Array(items) => {
            for (idx, item) in items.into_iter().enumerate() {
                let next_key = join_key(prefix, &idx.to_string(), sep);
                flatten_json_value(&next_key, item, sep, path, source_label, entries)?;
            }
            Ok(())
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let next_key = join_key(prefix, &k, sep);
                flatten_json_value(&next_key, v, sep, path, source_label, entries)?;
            }
            Ok(())
        }
    }
}

fn load_toml_metrics(
    path: &Path,
    source_label: &str,
    sep: &str,
    entries: &mut BTreeMap<String, MetricEntry>,
) -> Result<()> {
    let raw = fs::read_to_string(path).map_err(|e| PaperlinkError::io(path, e))?;
    let parsed: toml::Value = toml::from_str(&raw).map_err(|e| PaperlinkError::MetricParse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;

    let toml::Value::Table(table) = parsed else {
        return Err(PaperlinkError::MetricParse {
            path: path.to_path_buf(),
            message: "top-level TOML value must be a table".to_owned(),
        });
    };

    for (k, v) in table {
        flatten_toml_value(&k, v, sep, path, source_label, entries)?;
    }
    Ok(())
}

fn flatten_toml_value(
    prefix: &str,
    value: toml::Value,
    sep: &str,
    path: &Path,
    source_label: &str,
    entries: &mut BTreeMap<String, MetricEntry>,
) -> Result<()> {
    match value {
        toml::Value::String(s) => insert_metric(
            entries,
            prefix.to_owned(),
            MetricValue::Text(s),
            source_label,
        ),
        toml::Value::Integer(i) => insert_metric(
            entries,
            prefix.to_owned(),
            MetricValue::Int(i),
            source_label,
        ),
        toml::Value::Float(f) => {
            if !f.is_finite() {
                return Err(PaperlinkError::MetricParse {
                    path: path.to_path_buf(),
                    message: format!("non-finite float for key `{prefix}`"),
                });
            }
            insert_metric(
                entries,
                prefix.to_owned(),
                MetricValue::Float(f),
                source_label,
            )
        }
        toml::Value::Boolean(b) => insert_metric(
            entries,
            prefix.to_owned(),
            MetricValue::Bool(b),
            source_label,
        ),
        toml::Value::Datetime(dt) => insert_metric(
            entries,
            prefix.to_owned(),
            MetricValue::Text(dt.to_string()),
            source_label,
        ),
        toml::Value::Array(items) => {
            for (idx, item) in items.into_iter().enumerate() {
                let next_key = join_key(prefix, &idx.to_string(), sep);
                flatten_toml_value(&next_key, item, sep, path, source_label, entries)?;
            }
            Ok(())
        }
        toml::Value::Table(table) => {
            for (k, v) in table {
                let next_key = join_key(prefix, &k, sep);
                flatten_toml_value(&next_key, v, sep, path, source_label, entries)?;
            }
            Ok(())
        }
    }
}

fn load_kv_csv_metrics(
    path: &Path,
    source_label: &str,
    entries: &mut BTreeMap<String, MetricEntry>,
) -> Result<()> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_path(path)
        .map_err(|e| PaperlinkError::MetricParse {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;

    for (row_idx, rec_res) in reader.records().enumerate() {
        let record = rec_res.map_err(|e| PaperlinkError::MetricParse {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        if record.len() != 2 {
            return Err(PaperlinkError::MetricParse {
                path: path.to_path_buf(),
                message: format!(
                    "row {} has {} columns (expected 2 columns `key,value`; use [[metrics.csv_tables]] for wide tables)",
                    row_idx + 1,
                    record.len()
                ),
            });
        }
        let raw_key = record.get(0).unwrap_or("").trim();
        let raw_val = record.get(1).unwrap_or("").trim();

        if row_idx == 0 && is_kv_csv_header(raw_key, raw_val) {
            continue;
        }
        if raw_key.is_empty() && raw_val.is_empty() {
            continue;
        }

        let value = parse_csv_scalar(raw_val);
        insert_metric(entries, raw_key.to_owned(), value, source_label)?;
    }

    Ok(())
}

fn is_kv_csv_header(col0: &str, col1: &str) -> bool {
    let c0 = col0.to_ascii_lowercase();
    let c1 = col1.to_ascii_lowercase();
    matches!(c0.as_str(), "key" | "metric" | "name") && matches!(c1.as_str(), "value" | "val")
}

fn load_csv_table_rule(
    canonical_code_dir: &Path,
    rule: &CsvTableRule,
    sep: &str,
    entries: &mut BTreeMap<String, MetricEntry>,
    source_digests: &mut BTreeMap<String, String>,
) -> Result<()> {
    let rel = validate_relative_path(Path::new(&rule.source))?;
    let candidate = canonical_code_dir.join(&rel);
    let canonical_src = validate_source_within(canonical_code_dir, &candidate)?;
    if !canonical_src.is_file() {
        return Err(PaperlinkError::MissingSource { path: candidate });
    }
    let source_slash = path_to_slash_string(&rel);

    if !source_digests.contains_key(&source_slash) {
        let (digest, _) = sha256_file(&canonical_src)?;
        source_digests.insert(source_slash.clone(), digest);
    }

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_path(&canonical_src)
        .map_err(|e| PaperlinkError::MetricParse {
            path: canonical_src.clone(),
            message: e.to_string(),
        })?;

    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| PaperlinkError::MetricParse {
            path: canonical_src.clone(),
            message: e.to_string(),
        })?
        .iter()
        .map(|h| h.trim().to_owned())
        .collect();

    let Some(id_idx) = headers.iter().position(|h| h == &rule.id_column) else {
        return Err(PaperlinkError::MetricParse {
            path: canonical_src,
            message: format!("id_column `{}` not found in CSV headers", rule.id_column),
        });
    };

    let prefix = rule.prefix.as_deref().unwrap_or("").trim();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();

    for (row_idx, rec_res) in reader.records().enumerate() {
        let record = rec_res.map_err(|e| PaperlinkError::MetricParse {
            path: canonical_src.clone(),
            message: e.to_string(),
        })?;
        let row_id = record.get(id_idx).unwrap_or("").trim();
        if row_id.is_empty() {
            return Err(PaperlinkError::MetricParse {
                path: canonical_src,
                message: format!("empty `{}` value on row {}", rule.id_column, row_idx + 2),
            });
        }
        if !seen_ids.insert(row_id.to_owned()) {
            return Err(PaperlinkError::DuplicateMetricKey {
                key: join_key(prefix, row_id, sep),
                first_source: source_slash.clone(),
                second_source: source_slash,
            });
        }

        for (col_idx, col_name) in headers.iter().enumerate() {
            if col_idx == id_idx {
                continue;
            }
            let cell = record.get(col_idx).unwrap_or("").trim();
            let base = join_key(prefix, row_id, sep);
            let full_key = join_key(&base, col_name, sep);
            insert_metric(entries, full_key, parse_csv_scalar(cell), &source_slash)?;
        }
    }

    Ok(())
}

fn parse_csv_scalar(raw: &str) -> MetricValue {
    if let Ok(i) = raw.parse::<i64>() {
        return MetricValue::Int(i);
    }
    if let Ok(u) = raw.parse::<u64>() {
        return MetricValue::Uint(u);
    }
    if let Ok(f) = raw.parse::<f64>() {
        if f.is_finite() {
            return MetricValue::Float(f);
        }
    }
    match raw {
        "true" => MetricValue::Bool(true),
        "false" => MetricValue::Bool(false),
        _ => MetricValue::Text(raw.to_owned()),
    }
}

/// Output representation produced by [`format_scalar`] before target-specific
/// escaping is applied by the renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormattedScalar {
    /// Plain formatted text (needs LaTeX/Typst escaping unless `raw = true`).
    Plain {
        /// Formatted scalar string.
        text: String,
        /// Skip LaTeX escaping when `true`.
        raw: bool,
    },
    /// Percentage number (`body` does not include `%`; renderer appends `\%` or `%`).
    Percent {
        /// Numeric body after scaling by 100 and applying decimals/thousands.
        body: String,
        /// Skip LaTeX escaping on `body` when `true`.
        raw: bool,
    },
    /// Scientific notation split into mantissa and base-10 exponent.
    Scientific {
        /// Mantissa string (e.g., `"2.3"`).
        mantissa: String,
        /// Integer exponent string (e.g., `"-4"`).
        exponent: String,
        /// Append `%` (or `\%` in LaTeX) when `percent = true` scaled the value by 100.
        percent: bool,
    },
}

/// Format a [`MetricValue`] according to an optional [`MetricFormatRule`].
#[must_use]
pub fn format_scalar(value: &MetricValue, rule: Option<&MetricFormatRule>) -> FormattedScalar {
    let default_rule = MetricFormatRule::default();
    let rule = rule.unwrap_or(&default_rule);

    if let Some(num) = value.as_f64() {
        let num = normalize_zero(num);

        if rule.scientific {
            let scaled = if rule.percent {
                normalize_zero(num * 100.0)
            } else {
                num
            };
            let (mantissa, exponent) = format_scientific_parts(scaled, rule.decimals);
            return FormattedScalar::Scientific {
                mantissa,
                exponent,
                percent: rule.percent,
            };
        }

        if rule.percent {
            let scaled = normalize_zero(num * 100.0);
            let mut body = match rule.decimals {
                Some(d) => format!("{scaled:.d$}"),
                None => scaled.to_string(),
            };
            if body == "-0"
                || body.starts_with("-0.") && body[1..].chars().all(|c| c == '0' || c == '.')
            {
                body = body.trim_start_matches('-').to_owned();
            }
            if let Some(sep) = rule.thousands.as_deref() {
                body = insert_thousands_sep(&body, sep);
            }
            return FormattedScalar::Percent {
                body,
                raw: rule.raw,
            };
        }

        let mut body = match (value, rule.decimals) {
            (MetricValue::Int(i), None) => i.to_string(),
            (MetricValue::Uint(u), None) => u.to_string(),
            (_, Some(d)) => {
                let mut s = format!("{num:.d$}");
                if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') {
                    s = s.trim_start_matches('-').to_owned();
                }
                s
            }
            (_, None) => num.to_string(),
        };

        if let Some(sep) = rule.thousands.as_deref() {
            body = insert_thousands_sep(&body, sep);
        }

        return FormattedScalar::Plain {
            text: body,
            raw: rule.raw,
        };
    }

    let text = match value {
        MetricValue::Bool(b) => b.to_string(),
        MetricValue::Text(s) => s.clone(),
        MetricValue::Int(_) | MetricValue::Uint(_) | MetricValue::Float(_) => unreachable!(),
    };
    FormattedScalar::Plain {
        text,
        raw: rule.raw,
    }
}

fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

fn format_scientific_parts(val: f64, decimals: Option<usize>) -> (String, String) {
    let raw = match decimals {
        Some(d) => format!("{val:.d$e}"),
        None => format!("{val:e}"),
    };
    match raw.split_once('e') {
        Some((m, e)) => (m.to_owned(), e.to_owned()),
        None => (raw, "0".to_owned()),
    }
}

/// Insert `sep` every 3 digits in the integer part of a decimal string.
#[must_use]
pub fn insert_thousands_sep(num_str: &str, sep: &str) -> String {
    if sep.is_empty() {
        return num_str.to_owned();
    }
    let (sign, rest) = match num_str.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", num_str),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };

    if int_part.len() <= 3 || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return num_str.to_owned();
    }

    let mut out = String::with_capacity(num_str.len() + (int_part.len() / 3) * sep.len());
    out.push_str(sign);
    let len = int_part.len();
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            out.push_str(sep);
        }
        out.push(ch);
    }
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn validates_allowed_and_disallowed_keys() {
        assert!(validate_metric_key("test_auroc").is_ok());
        assert!(validate_metric_key("model-v2.acc").is_ok());
        assert!(validate_metric_key("").is_err());
        assert!(validate_metric_key("has space").is_err());
        assert!(validate_metric_key("bad{brace}").is_err());
        assert!(validate_metric_key("bad\nkey").is_err());
    }

    #[test]
    fn loads_json_toml_and_csv_and_rejects_duplicates() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(dir.path().join("outputs")).unwrap();
        fs::write(
            dir.path().join("outputs/metrics.json"),
            r#"{"test": {"auroc": 0.9142}, "n_samples": 12400, "ignored": null}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("outputs/extra.toml"),
            "train_accuracy = 0.9421\nlabel = \"A_B & C\"\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("outputs/kv.csv"),
            "key,value\np_value,0.00023\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("outputs/cohorts.csv"),
            "cohort,auc,n\nukb,0.88,500\n",
        )
        .unwrap();

        let cfg = MetricsConfig {
            sources: vec![
                "outputs/metrics.json".to_owned(),
                "outputs/extra.toml".to_owned(),
                "outputs/kv.csv".to_owned(),
            ],
            csv_tables: vec![CsvTableRule {
                source: "outputs/cohorts.csv".to_owned(),
                id_column: "cohort".to_owned(),
                prefix: Some("cohort".to_owned()),
            }],
            ..MetricsConfig::default()
        };

        let loaded = load_metrics(&canonical, &cfg).unwrap();
        assert_eq!(loaded.entries.len(), 7);
        assert_eq!(
            loaded.entries["test_auroc"].value,
            MetricValue::Float(0.9142)
        );
        assert_eq!(loaded.entries["n_samples"].value, MetricValue::Int(12400));
        assert_eq!(
            loaded.entries["cohort_ukb_auc"].value,
            MetricValue::Float(0.88)
        );
        assert_eq!(loaded.entries["cohort_ukb_n"].value, MetricValue::Int(500));

        // Duplicate key across two sources must fail.
        fs::write(dir.path().join("outputs/dup.toml"), "n_samples = 99\n").unwrap();
        let mut dup_cfg = cfg;
        dup_cfg.sources.push("outputs/dup.toml".to_owned());
        assert!(matches!(
            load_metrics(&canonical, &dup_cfg),
            Err(PaperlinkError::DuplicateMetricKey { key, .. }) if key == "n_samples"
        ));
    }

    #[test]
    fn formats_decimals_percent_thousands_and_scientific() {
        let f_auroc = MetricFormatRule {
            decimals: Some(3),
            ..Default::default()
        };
        assert_eq!(
            format_scalar(&MetricValue::Float(0.9142), Some(&f_auroc)),
            FormattedScalar::Plain {
                text: "0.914".to_owned(),
                raw: false,
            }
        );

        let f_pct = MetricFormatRule {
            percent: true,
            decimals: Some(1),
            ..Default::default()
        };
        assert_eq!(
            format_scalar(&MetricValue::Float(0.9421), Some(&f_pct)),
            FormattedScalar::Percent {
                body: "94.2".to_owned(),
                raw: false,
            }
        );

        let f_thou = MetricFormatRule {
            thousands: Some(",".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            format_scalar(&MetricValue::Int(12_400), Some(&f_thou)),
            FormattedScalar::Plain {
                text: "12,400".to_owned(),
                raw: false,
            }
        );
        assert_eq!(insert_thousands_sep("-1234567.89", ","), "-1,234,567.89");

        let f_sci = MetricFormatRule {
            scientific: true,
            decimals: Some(1),
            ..Default::default()
        };
        assert_eq!(
            format_scalar(&MetricValue::Float(0.00023), Some(&f_sci)),
            FormattedScalar::Scientific {
                mantissa: "2.3".to_owned(),
                exponent: "-4".to_owned(),
                percent: false,
            }
        );

        let f_sci_pct = MetricFormatRule {
            scientific: true,
            percent: true,
            decimals: Some(1),
            ..Default::default()
        };
        assert_eq!(
            format_scalar(&MetricValue::Float(0.00023), Some(&f_sci_pct)),
            FormattedScalar::Scientific {
                mantissa: "2.3".to_owned(),
                exponent: "-2".to_owned(),
                percent: true,
            }
        );

        assert_eq!(
            parse_csv_scalar("18446744073709551615"),
            MetricValue::Uint(u64::MAX)
        );
    }

    #[test]
    fn rejects_directory_as_metric_source() {
        let dir = TempDir::new().unwrap();
        let canonical = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(dir.path().join("outputs/not_a_file.json")).unwrap();
        let cfg = MetricsConfig {
            sources: vec!["outputs/not_a_file.json".to_owned()],
            ..MetricsConfig::default()
        };
        assert!(matches!(
            load_metrics(&canonical, &cfg),
            Err(PaperlinkError::MissingSource { .. })
        ));
    }
}
