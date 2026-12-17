//! Configuration types and environment loading for `suyori-plugin-intel-rules`.

use std::path::PathBuf;

use suyori_contracts::buffa_types::google::protobuf::{Struct, value::Kind};
use suyori_plugin_sdk::ConfigValidation;

use crate::IntelRulesError;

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
    /// (`SUYORI_RULE_PACKS_DIR`).
    pub rule_packs_dir: Option<PathBuf>,
    /// Optional inline rule packs loaded alongside `rule_packs_dir`.
    pub inline_packs: Vec<InlineRulePack>,
}

impl IntelRulesConfig {
    /// Load configuration from environment variables.
    pub fn from_env() -> Result<Self, IntelRulesError> {
        let mut cfg = Self::default();
        if let Ok(dir) = std::env::var("SUYORI_RULE_PACKS_DIR")
            && !dir.trim().is_empty()
        {
            cfg.rule_packs_dir = Some(PathBuf::from(dir.trim()));
        }
        Ok(cfg)
    }
}

/// Validate declarative configuration passed via `PluginService::ValidateConfig`.
pub fn validate_declarative_config(config: Option<&Struct>) -> ConfigValidation {
    let mut result = ConfigValidation::ok();
    let Some(cfg) = config else {
        return result;
    };

    if let Some(val) = cfg.fields.get("rule_packs_dir") {
        match &val.kind {
            Some(Kind::StringValue(raw)) if !raw.trim().is_empty() => {}
            _ => {
                result = result.with_error("rule_packs_dir must be a non-empty string");
            }
        }
    }

    result
}
