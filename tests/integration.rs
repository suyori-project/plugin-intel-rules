//! Integration and conformance tests for `suyori-plugin-intel-rules`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use http::Uri;
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::{ListValue, Struct, Value, value::Kind};
use suyori_contracts::connectrpc::client::{ClientConfig, ServiceTransport};
use suyori_contracts::connectrpc::{ConnectRpcService, ErrorCode, Protocol};
use suyori_contracts::suyori::common::v1::{CanonicalRef, MediaDomain};
use suyori_contracts::suyori::plugin::v1::{
    AnalyzeCandidatesRequest, FetchRulePackRequest, GetReleaseIntelligenceCapabilitiesRequest,
    ListRulePacksRequest, PluginServiceClient, ReleaseCandidate,
    ReleaseIntelligencePluginServiceClient, ReleaseProtocol, ValidateConfigRequest,
};
use suyori_plugin_intel_rules::{
    InlineRulePack, IntelRulesConfig, RulePackStore, build_axum_router, build_router,
};
use suyori_plugin_sdk::bind_axum;
use suyori_plugin_sdk::conformance::{assert_plugin_conformance, assert_plugin_conformance_tcp};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn client_config() -> ClientConfig {
    let uri: Uri = "http://localhost".parse().expect("valid synthetic URI");
    ClientConfig::new(uri).with_protocol(Protocol::Connect)
}

fn packs_fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/packs")
}

fn candidate(id: &str, title: &str, attrs: &[(&str, &str)]) -> ReleaseCandidate {
    let attributes: HashMap<String, String> = attrs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    ReleaseCandidate {
        candidate_id: id.to_owned(),
        title: title.to_owned(),
        protocol: EnumValue::from(ReleaseProtocol::RELEASE_PROTOCOL_HTTP_DIRECT),
        indexer_name: "generic_feed".to_owned(),
        size_bytes: 1_500_000_000,
        attributes: attributes.into_iter().collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn base_plugin_conformance_passes() {
    let router = build_router(IntelRulesConfig::default());
    assert_plugin_conformance(router)
        .await
        .expect("plugin-intel-rules must satisfy base conformance");
}

#[tokio::test]
async fn rule_pack_listing_fetching_and_candidate_analysis() {
    let config = IntelRulesConfig {
        rule_packs_dir: Some(packs_fixture_dir()),
        ..IntelRulesConfig::default()
    };
    let router = build_router(config);
    let client = ReleaseIntelligencePluginServiceClient::new(
        ServiceTransport::new(ConnectRpcService::new(router)),
        client_config(),
    );

    // 1. Capabilities
    let caps = client
        .get_release_intelligence_capabilities(GetReleaseIntelligenceCapabilitiesRequest::default())
        .await
        .expect("GetReleaseIntelligenceCapabilities")
        .into_view()
        .to_owned_message()
        .capabilities
        .into_option()
        .expect("capabilities");
    assert_eq!(
        caps.supported_domains,
        vec![
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
        ]
    );
    assert!(caps.supports_candidate_annotations);
    assert!(caps.supports_rule_packs);
    assert!(!caps.supports_file_hash_verification);

    // 2. ListRulePacks returns both YAML and JSON packs sorted by pack_id
    let list = client
        .list_rule_packs(ListRulePacksRequest::default())
        .await
        .expect("ListRulePacks")
        .into_view()
        .to_owned_message()
        .packs;
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].pack_id, "anime_quality_rules");
    assert_eq!(list[0].revision, "2026.01");
    assert_eq!(
        list[0].domain,
        EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME)
    );
    assert_eq!(list[1].pack_id, "movie_archival_rules");
    assert_eq!(
        list[1].domain,
        EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE)
    );

    // 3. FetchRulePack returns raw bytes and format
    let fetched = client
        .fetch_rule_pack(FetchRulePackRequest {
            pack_id: "anime_quality_rules".to_owned(),
            ..Default::default()
        })
        .await
        .expect("FetchRulePack")
        .into_view()
        .to_owned_message();
    assert_eq!(fetched.format, "yaml");
    assert_eq!(
        fetched
            .descriptor
            .into_option()
            .expect("descriptor")
            .pack_id,
        "anime_quality_rules"
    );
    let raw_text = String::from_utf8(fetched.content).expect("UTF-8 yaml");
    assert!(raw_text.contains("signal_key: dual_audio"));

    // Missing pack returns NotFound
    let missing = client
        .fetch_rule_pack(FetchRulePackRequest {
            pack_id: "does_not_exist".to_owned(),
            ..Default::default()
        })
        .await
        .expect_err("missing pack must return NotFound");
    assert_eq!(missing.code, ErrorCode::NotFound);

    // 4. AnalyzeCandidates on Anime domain
    let anime_resp = client
        .analyze_candidates(AnalyzeCandidatesRequest {
            media: MessageField::some(CanonicalRef {
                canonical_id: "01940000-0000-7000-8000-000000000001".to_owned(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
                ..Default::default()
            }),
            candidates: vec![
                candidate(
                    "cand-1",
                    "Example Series - 01 [1080p HEVC 10-bit Dual-Audio].mkv",
                    &[("container", "mkv")],
                ),
                candidate(
                    "cand-2",
                    "Example Series - 01 [1080p BluRay REMUX Dual-Audio Dub-Only].mkv",
                    &[("container", "mkv")],
                ),
                candidate(
                    "cand-3",
                    "Example Series - 01 [1080p HEVC 10-bit].mp4",
                    &[("container", "mp4")],
                ),
            ],
            ..Default::default()
        })
        .await
        .expect("AnalyzeCandidates anime")
        .into_view()
        .to_owned_message();

    // cand-1 matches dual_audio (+15) and hevc_10bit (+20)
    let cand1_signals: Vec<_> = anime_resp
        .signals
        .iter()
        .filter(|s| s.candidate_id == "cand-1")
        .collect();
    assert_eq!(cand1_signals.len(), 2);
    assert!(cand1_signals.iter().any(|s| {
        s.signal_key == "dual_audio"
            && s.score_delta_hint == 15
            && s.badges == vec!["Dual Audio"]
            && s.tier == "preferred"
    }));
    assert!(cand1_signals.iter().any(|s| {
        s.signal_key == "hevc_10bit"
            && s.score_delta_hint == 20
            && s.badges == vec!["10-bit", "HEVC"]
    }));

    // cand-2 matches remux_source (+30) only; dual_audio is excluded by `exclude_regex` (Dub-Only)
    let cand2_signals: Vec<_> = anime_resp
        .signals
        .iter()
        .filter(|s| s.candidate_id == "cand-2")
        .collect();
    assert_eq!(cand2_signals.len(), 1);
    assert_eq!(cand2_signals[0].signal_key, "remux_source");
    assert_eq!(cand2_signals[0].score_delta_hint, 30);
    assert_eq!(cand2_signals[0].badges, vec!["REMUX"]);

    // cand-3 does not match hevc_10bit because required_attributes container=mkv fails (has mp4)
    assert!(
        !anime_resp
            .signals
            .iter()
            .any(|s| s.candidate_id == "cand-3")
    );

    // 5. AnalyzeCandidates on Movie domain evaluates only movie_archival_rules (not anime rules)
    let movie_resp = client
        .analyze_candidates(AnalyzeCandidatesRequest {
            media: MessageField::some(CanonicalRef {
                canonical_id: "01940000-0000-7000-8000-000000000002".to_owned(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                ..Default::default()
            }),
            candidates: vec![candidate(
                "mov-1",
                "Example Film 2024 2160p UHD REMUX Dual-Audio.mkv",
                &[("hdr", "HDR10")],
            )],
            ..Default::default()
        })
        .await
        .expect("AnalyzeCandidates movie")
        .into_view()
        .to_owned_message();

    assert_eq!(movie_resp.signals.len(), 1);
    assert_eq!(movie_resp.signals[0].signal_key, "uhd_remux");
    assert_eq!(movie_resp.signals[0].score_delta_hint, 35);
    assert_eq!(movie_resp.signals[0].badges, vec!["4K", "REMUX"]);
}

#[path = "integration/inference.rs"]
mod inference;
#[path = "integration/validation.rs"]
mod validation;

#[tokio::test]
async fn axum_router_serves_healthz_and_conformance() {
    let router = build_axum_router(IntelRulesConfig {
        rule_packs_dir: Some(packs_fixture_dir()),
        ..IntelRulesConfig::default()
    });
    let bound = bind_axum("127.0.0.1:0".parse().expect("addr"), router)
        .await
        .expect("bind axum");
    let addr = bound.local_addr();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let _ = bound
            .serve_until(async move {
                let _ = rx.await;
            })
            .await;
    });

    assert_plugin_conformance_tcp(addr)
        .await
        .expect("axum TCP conformance");

    let mut stream = TcpStream::connect(addr).await.expect("connect /healthz");
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .expect("write /healthz request");
    let mut raw_resp = String::new();
    stream
        .read_to_string(&mut raw_resp)
        .await
        .expect("read /healthz response");
    assert!(raw_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(raw_resp.contains("\"state\":\"healthy\""));

    let _ = tx.send(());
    let _ = server.await;
}
