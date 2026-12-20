//! Configuration types, environment loading, and deep validation for `suyori-plugin-intel-rules`.

use std::path::{Path, PathBuf};

use suyori_contracts::buffa_types::google::protobuf::{Struct, value::Kind};
use suyori_plugin_sdk::ConfigValidation;

use crate::IntelRulesError;
use crate::engine::RulePackStore;

/// An in-memory declarative rule pack source (`yaml` or `json`).
#[derive(Debug, Clone)]
pub struct InlineRulePack {
    /// Serialization format (`"yaml"` or `"json"`).
    pub format: String,
    /// Raw UTF-8 rule pack document content.
    pub content: String,
}

/// Runtime configuration for the declarative release intelligence rules plugin.
#[derive(Debug, Clone)]
pub struct IntelRulesConfig {
    /// Optional directory containing `.yaml`, `.yml`, and `.json` rule pack files
    /// (`SUYORI_RULE_PACKS_DIR` / `RULE_PACKS_DIR`).
    pub rule_packs_dir: Option<PathBuf>,
    /// Optional explicit list of rule pack files loaded alongside `rule_packs_dir`
    /// (`SUYORI_RULE_PACK_PATHS` / `RULE_PACK_PATHS`).
    pub rule_pack_paths: Vec<PathBuf>,
    /// Optional inline rule packs loaded alongside `rule_packs_dir`.
    pub inline_packs: Vec<InlineRulePack>,
    /// Public HTTPS documents. An optional #sha256=<hex> pins the source bytes.
    pub rule_pack_urls: Vec<String>,
    /// Persist verified remote bodies between restarts if this directory is set.
    pub cache_dir: Option<PathBuf>,
    /// How often to recheck local and remote sources, in seconds.
    pub refresh_interval_secs: u64,
    /// Bundled IDs to load. By default all bundles load only when there are no custom sources.
    pub bundled_packs: Option<Vec<String>>,
}

impl Default for IntelRulesConfig {
    fn default() -> Self {
        Self {
            rule_packs_dir: None,
            rule_pack_paths: Vec::new(),
            inline_packs: Vec::new(),
            rule_pack_urls: Vec::new(),
            cache_dir: None,
            refresh_interval_secs: 900,
            bundled_packs: None,
        }
    }
}

impl IntelRulesConfig {
    /// Load configuration from environment variables.
    pub fn from_env() -> Result<Self, IntelRulesError> {
        let mut cfg = Self::default();
        if let Some(dir) = env_non_empty(&["SUYORI_RULE_PACKS_DIR", "RULE_PACKS_DIR"]) {
            cfg.rule_packs_dir = Some(PathBuf::from(dir));
        }
        if let Some(paths) = env_non_empty(&[
            "SUYORI_RULE_PACK_PATHS",
            "RULES_PACK_PATHS",
            "RULE_PACK_PATHS",
        ]) {
            cfg.rule_pack_paths = parse_path_list(&paths);
            if cfg.rule_pack_paths.is_empty() {
                return Err(IntelRulesError::Config(
                    "empty list of rule pack paths".into(),
                ));
            }
        }
        if let Some(urls) = env_non_empty(&["SUYORI_RULE_PACK_URLS", "RULES_PACK_URLS"]) {
            cfg.rule_pack_urls = comma_list(&urls);
        }
        if let Some(ids) = env_non_empty(&["SUYORI_RULE_PACK_BUNDLES", "RULES_PACK_BUNDLES"]) {
            cfg.bundled_packs = Some(comma_list(&ids));
        }
        cfg.cache_dir = env_non_empty(&["SUYORI_RULE_PACK_CACHE_DIR", "RULES_PACK_CACHE_DIR"])
            .map(PathBuf::from);
        if let Some(seconds) = env_non_empty(&[
            "SUYORI_RULE_PACK_REFRESH_SECONDS",
            "RULES_PACK_REFRESH_SECONDS",
        ]) {
            cfg.refresh_interval_secs = seconds.parse().map_err(|_| {
                IntelRulesError::Config("invalid rule pack refresh interval".into())
            })?;
        }
        crate::refresh::validate(&cfg)?;
        Ok(cfg)
    }
}

fn comma_list(raw: &str) -> Vec<String> {
    raw.split(',').map(|s| s.trim().to_owned()).collect()
}

/// Validate declarative configuration passed via `PluginService::ValidateConfig`.
pub fn validate_declarative_config(config: Option<&Struct>) -> ConfigValidation {
    validate_declarative_config_with_fallback(config, None, &[])
}

/// Validate declarative configuration passed via `PluginService::ValidateConfig`, falling back to
/// the plugin's currently configured directory/paths when no path fields are provided in `config`.
pub fn validate_declarative_config_with_fallback(
    config: Option<&Struct>,
    configured_dir: Option<&Path>,
    configured_paths: &[PathBuf],
) -> ConfigValidation {
    let mut cfg = IntelRulesConfig {
        rule_packs_dir: configured_dir.map(Path::to_path_buf),
        rule_pack_paths: configured_paths.to_vec(),
        ..Default::default()
    };
    if let Some(values) = config
        && let Err(err) = apply_declarative(&mut cfg, values)
    {
        return ConfigValidation::ok().with_error(err);
    }
    // Validate the declaration without fetching an RPC caller's URLs.
    match crate::refresh::validate(&cfg).and_then(|_| RulePackStore::configured(&cfg, Vec::new())) {
        Ok(store) if store.total_rule_count() == 0 && cfg.rule_pack_urls.is_empty() => {
            ConfigValidation::ok().with_error("configured sources have no rules")
        }
        Ok(_) => ConfigValidation::ok(),
        Err(err) => ConfigValidation::ok().with_error(err.to_string()),
    }
}

fn apply_declarative(cfg: &mut IntelRulesConfig, values: &Struct) -> Result<(), String> {
    if values.fields.contains_key("pack_dir") && values.fields.contains_key("rule_packs_dir") {
        return Err("provide one rule pack directory".into());
    }
    if [
        "pack_dir",
        "rule_packs_dir",
        "rule_pack_paths",
        "rule_pack_urls",
        "bundled_packs",
    ]
    .iter()
    .any(|k| values.fields.contains_key(*k))
    {
        cfg.rule_packs_dir = None;
        cfg.rule_pack_paths.clear();
    }
    for (key, value) in &values.fields {
        let invalid = || format!("invalid rule pack setting: {key}");
        match (key.as_str(), &value.kind) {
            ("rule_packs_dir" | "pack_dir", Some(Kind::StringValue(dir)))
                if !dir.trim().is_empty() =>
            {
                cfg.rule_packs_dir = Some(PathBuf::from(dir.trim()))
            }
            ("cache_dir", Some(Kind::StringValue(dir))) if !dir.trim().is_empty() => {
                cfg.cache_dir = Some(PathBuf::from(dir.trim()))
            }
            ("refresh_interval_secs", Some(Kind::NumberValue(n)))
                if n.fract() == 0.0 && (1.0..=31_536_000.0).contains(n) =>
            {
                cfg.refresh_interval_secs = *n as u64
            }
            ("rule_pack_urls" | "rule_pack_paths" | "bundled_packs", kind) => {
                let entries = match kind {
                    Some(Kind::StringValue(raw))
                        if !raw.trim().is_empty() && key == "rule_pack_paths" =>
                    {
                        parse_path_list(raw)
                            .into_iter()
                            .map(|p| p.display().to_string())
                            .collect()
                    }
                    Some(Kind::StringValue(raw)) if !raw.trim().is_empty() => comma_list(raw),
                    Some(Kind::ListValue(list)) => list
                        .values
                        .iter()
                        .map(|entry| match &entry.kind {
                            Some(Kind::StringValue(raw)) if !raw.trim().is_empty() => {
                                Ok(raw.trim().to_owned())
                            }
                            _ => Err(invalid()),
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                    _ => return Err(invalid()),
                };
                if entries.is_empty() {
                    return Err(invalid());
                }
                match key.as_str() {
                    "rule_pack_urls" => cfg.rule_pack_urls = entries,
                    "bundled_packs" => cfg.bundled_packs = Some(entries),
                    _ => cfg.rule_pack_paths = entries.into_iter().map(PathBuf::from).collect(),
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

fn env_non_empty(keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn parse_path_list(raw: &str) -> Vec<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let sep = if trimmed.contains(',') {
        ','
    } else if trimmed.contains(':') && !Path::new(trimmed).exists() {
        ':'
    } else {
        ','
    };
    trimmed
        .split(sep)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}
