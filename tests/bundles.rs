//! Exercise bundled packs and explicit indexer attributes on the public handler.
use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use suyori_contracts::buffa::MessageField;
use suyori_contracts::buffa_types::google::protobuf::{Struct, Value, value::Kind};
use suyori_contracts::connectrpc::client::{ClientConfig, ServiceTransport};
use suyori_contracts::connectrpc::{ConnectRpcService, Protocol};
use suyori_contracts::suyori::common::v1::{CanonicalRef, MediaDomain};
use suyori_contracts::suyori::plugin::v1::{
    AnalyzeCandidatesRequest, CandidateSignal, FetchRulePackRequest, ListRulePacksRequest,
    ReleaseCandidate, ReleaseIntelligencePluginServiceClient,
};
use suyori_plugin_intel_rules::config::validate_declarative_config;
use suyori_plugin_intel_rules::{
    InlineRulePack, IntelRulesConfig, RulePackStore, try_build_router,
};

fn client(
    config: IntelRulesConfig,
) -> ReleaseIntelligencePluginServiceClient<ServiceTransport<ConnectRpcService>> {
    ReleaseIntelligencePluginServiceClient::new(
        ServiceTransport::new(ConnectRpcService::new(try_build_router(config).unwrap())),
        ClientConfig::new("http://localhost".parse().unwrap()).with_protocol(Protocol::Connect),
    )
}

fn entry(title: &str) -> ReleaseCandidate {
    ReleaseCandidate {
        candidate_id: "entry".into(),
        title: title.into(),
        ..Default::default()
    }
}

async fn signals(domain: MediaDomain, cand: ReleaseCandidate) -> Vec<CandidateSignal> {
    client(IntelRulesConfig::default())
        .analyze_candidates(AnalyzeCandidatesRequest {
            media: MessageField::some(CanonicalRef {
                domain: domain.into(),
                ..Default::default()
            }),
            candidates: vec![cand],
            ..Default::default()
        })
        .await
        .unwrap()
        .into_view()
        .to_owned_message()
        .signals
}

#[tokio::test]
async fn all_bundled_descriptors_refer_to_the_exact_raw_rules() {
    let c = client(IntelRulesConfig::default());
    let desc = c
        .list_rule_packs(ListRulePacksRequest::default())
        .await
        .unwrap()
        .into_view()
        .to_owned_message()
        .packs;
    let ids: Vec<_> = desc.iter().map(|d| d.pack_id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "anime-quality",
            "movies-trash",
            "shows-trash",
            "tv-safe-compat"
        ]
    );
    for descriptor in desc {
        let fetched = c
            .fetch_rule_pack(FetchRulePackRequest {
                pack_id: descriptor.pack_id.clone(),
                ..Default::default()
            })
            .await
            .unwrap()
            .into_view()
            .to_owned_message();
        assert_eq!(fetched.format, "yaml");
        assert_eq!(
            descriptor.revision,
            format!("sha256:{:x}", Sha256::digest(&fetched.content))
        );
        assert_eq!(fetched.descriptor.as_option(), Some(&descriptor));
    }
}

#[tokio::test]
async fn scoring_has_stable_order_and_no_cross_domain_signals() {
    let candidate = entry("Example_2160p_BluRay_REMUX_HDR10_DTS-HD.MA.5.1-FraMeSToR.mkv");
    let result = signals(MediaDomain::MEDIA_DOMAIN_MOVIE, candidate.clone()).await;
    assert_eq!(
        result,
        signals(MediaDomain::MEDIA_DOMAIN_MOVIE, candidate.clone()).await
    );
    let keys: Vec<_> = result.iter().map(|s| s.signal_key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "ultra_hd",
            "remux_source",
            "hdr10_video",
            "lossless_audio",
            "group_tier_1"
        ]
    );
    assert_eq!(
        result.iter().map(|s| s.score_delta_hint).sum::<i32>(),
        19 + 27 + 9 + 13 + 12
    );
    assert!(
        result
            .iter()
            .all(|s| s.metadata["pack_id"] == "movies-trash")
    );
    assert!(
        signals(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED, candidate)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn explicit_values_win_and_ambiguous_metadata_is_never_lossless() {
    let mut candidate = entry("Example.S01E03.2160p.DV.HEVC.DDP5.1.Atmos.mkv");
    for (key, val) in [
        ("height", "1080"),
        ("hdr_profile", "SDR"),
        ("video_codec", "h264"),
        ("group", "ntb"),
    ] {
        candidate.attributes.insert(key.into(), val.into());
    }
    let result = signals(MediaDomain::MEDIA_DOMAIN_SHOW, candidate).await;
    let keys: Vec<_> = result.iter().map(|s| s.signal_key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "full_hd",
            "enhanced_audio",
            "sdr_video",
            "group_tier_1",
            "tv_avc_dolby"
        ]
    );
    let ids: BTreeSet<_> = result
        .iter()
        .map(|s| s.metadata["pack_id"].as_str())
        .collect();
    assert_eq!(ids, BTreeSet::from(["shows-trash", "tv-safe-compat"]));
    let mut unknown = entry("Example.Atmos");
    unknown.languages = vec!["ja".into(), "JA".into(), "und".into()];
    assert!(
        signals(MediaDomain::MEDIA_DOMAIN_ANIME, unknown)
            .await
            .is_empty()
    );
    let anime = signals(
        MediaDomain::MEDIA_DOMAIN_ANIME,
        entry("[SCY] Sample - 10 [1920x1080][Dual-Audio][FLAC]"),
    )
    .await;
    assert_eq!(
        anime
            .iter()
            .map(|s| s.signal_key.as_str())
            .collect::<Vec<_>>(),
        ["full_hd", "lossless_audio", "dual_audio", "group_tier_1"]
    );
}

#[test]
fn custom_sources_do_not_silently_gain_bundled_scores() {
    let inline = InlineRulePack {
        format: "yaml".into(),
        content: include_str!("../packs/anime-quality.yaml").into(),
    };
    let mut cfg = IntelRulesConfig {
        inline_packs: vec![inline],
        ..Default::default()
    };
    assert!(try_build_router(cfg.clone()).is_ok());
    cfg.bundled_packs = Some(vec!["anime-quality".into()]);
    assert!(try_build_router(cfg.clone()).is_err());
    cfg.bundled_packs = Some(vec!["unknown".into()]);
    assert!(try_build_router(cfg).is_err());
}

#[test]
fn malformed_choices_and_reserved_identity_fields_are_rejected() {
    for raw in [
        "attribute_choices: {source: []}",
        "attribute_choices: {source: ['']}",
        "required_attributes: {source: ' '}",
        "required_attributes: {'': remux}",
        "match_all_regex: ['']",
        "match_any_regex: [' ']",
        "required_attributes: {source: remux}\n    metadata: {pack_id: spoof}",
        "required_attributes: {source: remux}\n    attribute_choices: {source: [bluray]}",
        "required_attributes: {source: remux}\n    unsupported: true",
    ] {
        let pack = InlineRulePack {
            format: "yaml".into(),
            content: format!("pack_id: a\nname: A\nrules:\n  - signal_key: abc\n    {raw}\n"),
        };
        assert!(RulePackStore::load(None, &[pack]).is_err());
    }
}

#[test]
fn reject_blank_documents_and_excessive_regex_compilation_across_packs() {
    let pack = |id: &str, rules: &str| InlineRulePack {
        format: "yaml".into(),
        content: format!("pack_id: {id}\nname: test\nrules: {rules}\n"),
    };
    assert!(RulePackStore::load(None, &[pack("empty", "[]")]).is_err());
    let rules = |count: usize| {
        format!(
            "\n  - signal_key: test\n    match_any_regex: [{}]",
            vec!["example"; count].join(", ")
        )
    };
    let first = pack("first", &rules(64));
    let second = pack("second", &rules(64));
    assert!(RulePackStore::load(None, &[first.clone(), second]).is_ok());
    let excess = pack("third", &rules(65));
    assert!(RulePackStore::load(None, &[first, excess]).is_err());
}

#[test]
fn validate_config_checks_declarative_urls_without_fetching_anything() {
    for (field, val, ok) in [
        (
            "rule_pack_urls",
            "https://rules.example.org/show.yaml",
            true,
        ),
        (
            "rule_pack_urls",
            "http://rules.example.org/show.yaml",
            false,
        ),
        ("rule_pack_urls", "https://127.0.0.1/a.json", false),
        ("bundled_packs", "anime-quality,shows-trash", true),
        ("bundled_packs", "unknown", false),
        ("rule_packs_typo", "value", false),
    ] {
        let mut cfg = Struct::default();
        cfg.fields.insert(
            field.into(),
            Value {
                kind: Some(Kind::StringValue(val.into())),
                ..Default::default()
            },
        );
        assert_eq!(
            validate_declarative_config(Some(&cfg)).errors.is_empty(),
            ok,
            "{field} {val}"
        );
    }
}
