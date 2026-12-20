//! ConnectRPC `PluginLifecycle` and `ReleaseIntelligencePluginService` implementation.

use std::sync::Arc;

use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::Struct;
use suyori_contracts::connectrpc::{
    ConnectError, Encodable, RequestContext, Response, ServiceRequest, ServiceResult,
};
use suyori_contracts::suyori::common::v1::MediaDomain;
use suyori_contracts::suyori::plugin::v1::{
    AnalyzeCandidatesRequest, AnalyzeCandidatesResponse, FetchRulePackRequest,
    FetchRulePackResponse, GetReleaseIntelligenceCapabilitiesRequest,
    GetReleaseIntelligenceCapabilitiesResponse, ListRulePacksRequest, ListRulePacksResponse,
    PluginCategory, PluginManifest, ReleaseIntelligenceCapabilities,
    ReleaseIntelligencePluginService,
};
use suyori_plugin_sdk::{ConfigValidation, HealthReport, ManifestBuilder, PluginLifecycle};

use crate::IntelRulesError;
use crate::config::{IntelRulesConfig, validate_declarative_config_with_fallback};
use crate::engine::RulePackStore;
use crate::refresh::Packs;

/// Canonical Suyori plugin manifest identifier for declarative release intelligence rules.
pub const PLUGIN_ID: &str = "intel_rules";

#[derive(Debug)]
struct IntelRulesInner {
    manifest: PluginManifest,
    config: IntelRulesConfig,
    packs: Packs,
}

/// Declarative release intelligence plugin handler implementing [`PluginLifecycle`] and
/// [`ReleaseIntelligencePluginService`].
#[derive(Debug, Clone)]
pub struct IntelRulesPlugin {
    inner: Arc<IntelRulesInner>,
}

impl IntelRulesPlugin {
    /// Construct a validated plugin instance, loading and compiling all configured rule packs.
    pub fn try_new(config: IntelRulesConfig) -> Result<Self, IntelRulesError> {
        let packs = Packs::load(&config)?;
        Ok(Self {
            inner: Arc::new(IntelRulesInner {
                manifest: build_manifest()?,
                config,
                packs,
            }),
        })
    }

    /// Infallible router builders must still fail closed on invalid configuration.
    pub(crate) fn new_infallible(config: IntelRulesConfig) -> Self {
        Self::try_new(config).unwrap_or_else(|_| {
            tracing::warn!("invalid rule pack configuration, analysis is disabled");
            Self {
                inner: Arc::new(IntelRulesInner {
                    manifest: build_manifest().unwrap_or_else(|_| fallback_manifest()),
                    config: IntelRulesConfig::default(),
                    packs: Packs::disabled(),
                }),
            }
        })
    }

    fn store(&self) -> Result<Arc<RulePackStore>, ConnectError> {
        let snapshot = self.inner.packs.read(&self.inner.config);
        if snapshot.store.total_rule_count() == 0 {
            return Err(ConnectError::unavailable(
                "no validated rule packs available",
            ));
        }
        Ok(snapshot.store)
    }
}

impl PluginLifecycle for IntelRulesPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.inner.manifest
    }

    async fn health_check(&self) -> HealthReport {
        let snapshot = self.inner.packs.read(&self.inner.config);
        let report = if snapshot.store.total_rule_count() == 0 {
            HealthReport::unhealthy("no validated rule packs available")
        } else if snapshot.stale {
            HealthReport::degraded("using the last validated rule packs")
        } else {
            HealthReport::healthy("ready")
        };
        report
            .with_detail("loaded_packs", snapshot.store.pack_count().to_string())
            .with_detail(
                "loaded_rules",
                snapshot.store.total_rule_count().to_string(),
            )
            .with_detail("loaded_remote_packs", snapshot.loaded_remote.to_string())
            .with_detail(
                "configured_remote_packs",
                self.inner.config.rule_pack_urls.len().to_string(),
            )
    }

    async fn validate_config(&self, config: Option<&Struct>) -> ConfigValidation {
        validate_declarative_config_with_fallback(
            config,
            self.inner.config.rule_packs_dir.as_deref(),
            &self.inner.config.rule_pack_paths,
        )
    }
}

impl ReleaseIntelligencePluginService for IntelRulesPlugin {
    async fn get_release_intelligence_capabilities<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, GetReleaseIntelligenceCapabilitiesRequest>,
    ) -> ServiceResult<impl Encodable<GetReleaseIntelligenceCapabilitiesResponse> + Send + use<'a>>
    {
        let capabilities = ReleaseIntelligenceCapabilities {
            supported_domains: vec![
                EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
                EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
            ],
            supports_candidate_annotations: true,
            supports_rule_packs: true,
            supports_file_hash_verification: false,
            ..Default::default()
        };

        Ok(Response::new(GetReleaseIntelligenceCapabilitiesResponse {
            capabilities: MessageField::some(capabilities),
            ..Default::default()
        }))
    }

    async fn analyze_candidates<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, AnalyzeCandidatesRequest>,
    ) -> ServiceResult<impl Encodable<AnalyzeCandidatesResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        let media_domain = req
            .media
            .as_option()
            .map(|m| m.domain)
            .unwrap_or_else(|| EnumValue::from(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED));

        let signals = self.store()?.analyze(media_domain, &req.candidates);
        Ok(Response::new(AnalyzeCandidatesResponse {
            signals,
            ..Default::default()
        }))
    }

    async fn list_rule_packs<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, ListRulePacksRequest>,
    ) -> ServiceResult<impl Encodable<ListRulePacksResponse> + Send + use<'a>> {
        let packs = self.store()?.list_descriptors();
        Ok(Response::new(ListRulePacksResponse {
            packs,
            ..Default::default()
        }))
    }

    async fn fetch_rule_pack<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, FetchRulePackRequest>,
    ) -> ServiceResult<impl Encodable<FetchRulePackResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        let pack_id = req.pack_id.trim();
        if pack_id.is_empty() {
            return Err(ConnectError::invalid_argument("pack_id must not be empty"));
        }

        let store = self.store()?;
        let pack = store
            .get(pack_id)
            .ok_or_else(|| ConnectError::not_found(format!("rule pack `{pack_id}` not found")))?;

        Ok(Response::new(FetchRulePackResponse {
            descriptor: MessageField::some(pack.descriptor()),
            format: pack.format().to_owned(),
            content: pack.raw_bytes().to_vec(),
            ..Default::default()
        }))
    }
}

fn build_manifest() -> Result<PluginManifest, IntelRulesError> {
    Ok(ManifestBuilder::new(
        PLUGIN_ID,
        "Declarative Release Intelligence Rules",
        env!("CARGO_PKG_VERSION"),
        "AGPL-3.0-or-later",
    )
    .category(PluginCategory::PLUGIN_CATEGORY_RELEASE_INTELLIGENCE)
    .domain(MediaDomain::MEDIA_DOMAIN_ANIME)
    .domain(MediaDomain::MEDIA_DOMAIN_SHOW)
    .domain(MediaDomain::MEDIA_DOMAIN_MOVIE)
    .supports_batching(true)
    .build()?)
}

fn fallback_manifest() -> PluginManifest {
    PluginManifest {
        id: PLUGIN_ID.to_owned(),
        name: "Declarative Release Intelligence Rules".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        contract_version: suyori_contracts::CONTRACT_VERSION.to_owned(),
        license_spdx: "AGPL-3.0-or-later".to_owned(),
        categories: vec![EnumValue::from(
            PluginCategory::PLUGIN_CATEGORY_RELEASE_INTELLIGENCE,
        )],
        supported_domains: vec![
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
        ],
        egress_hosts_hint: Vec::new(),
        supports_batching: true,
        ..Default::default()
    }
}
