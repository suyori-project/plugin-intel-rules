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
#[derive(Debug, Clone, Default)]
pub struct IntelRulesConfig {
    /// Optional directory containing `.yaml`, `.yml`, and `.json` rule pack files
    /// (`SUYORI_RULE_PACKS_DIR` / `RULE_PACKS_DIR`).
    pub rule_packs_dir: Option<PathBuf>,
    /// Optional explicit list of rule pack files loaded alongside `rule_packs_dir`
    /// (`SUYORI_RULE_PACK_PATHS` / `RULE_PACK_PATHS`).
    pub rule_pack_paths: Vec<PathBuf>,
    /// Optional inline rule packs loaded alongside `rule_packs_dir`.
    pub inline_packs: Vec<InlineRulePack>,
}

impl IntelRulesConfig {
    /// Load configuration from environment variables.
    pub fn from_env() -> Result<Self, IntelRulesError> {
        let mut cfg = Self::default();
        if let Some(dir) = env_non_empty(&["SUYORI_RULE_PACKS_DIR", "RULE_PACKS_DIR"]) {
            cfg.rule_packs_dir = Some(PathBuf::from(dir));
        }
        if let Some(paths) = env_non_empty(&["SUYORI_RULE_PACK_PATHS", "RULE_PACK_PATHS"]) {
            cfg.rule_pack_paths = parse_path_list(&paths);
        }
        Ok(cfg)
    }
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
    let mut result = ConfigValidation::ok();
    let mut dir_to_validate: Option<PathBuf> = None;
    let mut paths_to_validate: Vec<PathBuf> = Vec::new();
    let mut struct_specified_sources = false;

    if let Some(cfg) = config {
        for key in ["rule_packs_dir", "pack_dir"] {
            if let Some(val) = cfg.fields.get(key) {
                struct_specified_sources = true;
                match &val.kind {
                    Some(Kind::StringValue(raw)) if !raw.trim().is_empty() => {
                        dir_to_validate = Some(PathBuf::from(raw.trim()));
                    }
                    _ => {
                        result = result.with_error(format!("{key} must be a non-empty string"));
                    }
                }
            }
        }

        if let Some(val) = cfg.fields.get("rule_pack_paths") {
            struct_specified_sources = true;
            match &val.kind {
                Some(Kind::StringValue(raw)) if !raw.trim().is_empty() => {
                    let parsed = parse_path_list(raw);
                    if parsed.is_empty() {
                        result = result
                            .with_error("rule_pack_paths must contain at least one file path");
                    } else {
                        paths_to_validate.extend(parsed);
                    }
                }
                Some(Kind::ListValue(list)) => {
                    for item in &list.values {
                        match &item.kind {
                            Some(Kind::StringValue(raw)) if !raw.trim().is_empty() => {
                                paths_to_validate.push(PathBuf::from(raw.trim()));
                            }
                            _ => {
                                result = result.with_error(
                                    "rule_pack_paths entries must be non-empty strings",
                                );
                            }
                        }
                    }
                }
                _ => {
                    result = result.with_error(
                        "rule_pack_paths must be a string or list of file path strings",
                    );
                }
            }
        }
    }

    if !struct_specified_sources {
        dir_to_validate = configured_dir.map(Path::to_path_buf);
        paths_to_validate = configured_paths.to_vec();
    }

    if !result.errors.is_empty() {
        return result;
    }

    if dir_to_validate.is_some() || !paths_to_validate.is_empty() {
        match RulePackStore::load_with_paths(dir_to_validate.as_deref(), &paths_to_validate, &[]) {
            Ok(store) => {
                if store.pack_count() == 0 {
                    result = result.with_warning(
                        "configured rule pack directory contains no .yaml/.yml/.json packs",
                    );
                }
            }
            Err(err) => {
                result = result.with_error(err.to_string());
            }
        }
    }

    result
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
