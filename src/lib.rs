//! Suyori v1 ConnectRPC declarative release intelligence plugin (`intel_rules`).
//!
//! Loads operator-defined YAML and JSON rule packs and evaluates `ReleaseCandidate` items into
//! structured `CandidateSignal` annotations across `Anime`, `Show`, and `Movie` domains.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod engine;
pub mod service;

use std::sync::Arc;

use suyori_contracts::connectrpc::Router;
use suyori_contracts::suyori::plugin::v1::ReleaseIntelligencePluginServiceExt;
use suyori_plugin_sdk::{PluginServer, SdkError};
use thiserror::Error;

pub use config::{InlineRulePack, IntelRulesConfig};
pub use engine::{CompiledRulePack, RulePackStore};
pub use service::{IntelRulesPlugin, PLUGIN_ID};

/// Errors returned while configuring or loading rule packs for `suyori-plugin-intel-rules`.
#[derive(Debug, Error)]
pub enum IntelRulesError {
    /// Invalid runtime configuration.
    #[error("configuration error: {0}")]
    Config(String),
    /// Error from `suyori-plugin-sdk`.
    #[error(transparent)]
    Sdk(#[from] SdkError),
    /// Error loading, parsing, or compiling a declarative rule pack.
    #[error("rule pack error: {0}")]
    RulePack(String),
}

/// Build a [`PluginServer`] with validated configuration and compiled rule packs.
pub fn try_build_server(config: IntelRulesConfig) -> Result<PluginServer, IntelRulesError> {
    let plugin = IntelRulesPlugin::try_new(config)?;
    Ok(PluginServer::with_lifecycle(plugin.clone())
        .register(|router| Arc::new(plugin).register(router)))
}

/// Build a validated ConnectRPC [`Router`] exposing `PluginService` and
/// `ReleaseIntelligencePluginService`.
pub fn try_build_router(config: IntelRulesConfig) -> Result<Router, IntelRulesError> {
    Ok(try_build_server(config)?.into_router())
}

/// Build a ConnectRPC [`Router`] mounting `PluginService` and `ReleaseIntelligencePluginService`
/// for in-process hosts such as `plugin-runner`.
pub fn build_router(config: IntelRulesConfig) -> Router {
    let plugin = IntelRulesPlugin::new_infallible(config);
    PluginServer::with_lifecycle(plugin.clone())
        .register(|router| Arc::new(plugin).register(router))
        .into_router()
}
