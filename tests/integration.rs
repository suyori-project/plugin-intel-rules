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

#[test]
fn inline_pack_validation_and_fallback_revision() {
    let valid = InlineRulePack {
        format: "yaml".to_owned(),
        content: r#"
pack_id: generic_audio
name: Generic Audio Signals
domain: any
rules:
  - signal_key: flac_audio
    tier: archival
    score_delta_hint: 10
    badges: ["FLAC"]
    match_any_regex: ["(?i)\\bflac\\b"]
"#
        .to_owned(),
    };

    let store = RulePackStore::load(None, std::slice::from_ref(&valid)).expect("valid inline pack");
    let desc = store.list_descriptors();
    assert_eq!(desc.len(), 1);
    assert!(desc[0].revision.starts_with("sha256:"));
    assert_eq!(desc[0].revision.len(), 7 + 64);

    // Domain `any` applies across Show, Movie, and Anime.
    let cands = vec![candidate("c1", "Show S01E01 1080p FLAC.mkv", &[])];
    assert_eq!(
        store
            .analyze(EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW), &cands)
            .len(),
        1
    );
    assert_eq!(
        store
            .analyze(EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE), &cands)
            .len(),
        1
    );

    // Duplicate pack_id rejected.
    assert!(RulePackStore::load(None, &[valid.clone(), valid]).is_err());

    // Rule with no positive matcher rejected.
    let empty_matcher = InlineRulePack {
        format: "yaml".to_owned(),
        content: r#"
pack_id: bad_empty
name: Bad Empty Rule
rules:
  - signal_key: vacuous
    score_delta_hint: 10
"#
        .to_owned(),
    };
    assert!(RulePackStore::load(None, &[empty_matcher]).is_err());
}

#[test]
fn strict_schema_rejects_unknown_fields_in_yaml_and_json() {
    let unknown_pack_field = InlineRulePack {
        format: "yaml".to_owned(),
        content: r#"
pack_id: typo_pack
name: Typo Pack
domain: anime
unknown_top_field: true
rules:
  - signal_key: flac
    match_any_regex: ["(?i)\\bflac\\b"]
"#
        .to_owned(),
    };
    let err = RulePackStore::load(None, &[unknown_pack_field])
        .expect_err("unknown top-level YAML field must fail loudly");
    assert!(
        err.to_string().contains("unknown_top_field"),
        "error should name unknown field, got: {err}"
    );

    let unknown_rule_field = InlineRulePack {
        format: "yaml".to_owned(),
        content: r#"
pack_id: typo_rule
name: Typo Rule
domain: anime
rules:
  - signal_key: hevc
    score_delta: 20
    match_any_regex: ["(?i)\\bhevc\\b"]
"#
        .to_owned(),
    };
    let err2 = RulePackStore::load(None, &[unknown_rule_field])
        .expect_err("unknown rule-level YAML field must fail loudly");
    assert!(
        err2.to_string().contains("score_delta"),
        "error should name unknown field, got: {err2}"
    );

    let unknown_json_field = InlineRulePack {
        format: "json".to_owned(),
        content: r#"{
            "pack_id": "json_typo",
            "name": "JSON Typo",
            "rules": [
                {
                    "signal_key": "remux",
                    "match_any_regex": ["(?i)\\bremux\\b"],
                    "extra_typo": 123
                }
            ]
        }"#
        .to_owned(),
    };
    assert!(
        RulePackStore::load(None, &[unknown_json_field]).is_err(),
        "unknown JSON rule field must fail loudly"
    );
}

#[tokio::test]
async fn deep_validate_config_rejects_missing_dir_and_malformed_packs() {
    static TMP_SEQ: AtomicUsize = AtomicUsize::new(1);
    let tmp_dir = std::env::temp_dir().join(format!(
        "suyori-intel-validate-{}-{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&tmp_dir).expect("mkdir");
    let bad_pack = tmp_dir.join("broken.yaml");
    std::fs::write(
        &bad_pack,
        "pack_id: bad\nname: Bad\nrules:\n  - signal_key: x\n    typo_key: 1\n    match_any_regex: [\"a\"]\n",
    )
    .expect("write bad pack");

    let svc = ConnectRpcService::new(build_router(IntelRulesConfig::default()));
    let client = PluginServiceClient::new(ServiceTransport::new(svc), client_config());

    // 1. Missing directory rejected via `pack_dir`.
    let mut missing_fields = HashMap::new();
    missing_fields.insert(
        "pack_dir".to_owned(),
        Value {
            kind: Some(Kind::StringValue("/nonexistent/suyori/packs".to_owned())),
            ..Default::default()
        },
    );
    let missing_resp = client
        .validate_config(ValidateConfigRequest {
            config: MessageField::some(Struct {
                fields: missing_fields.into_iter().collect(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("validate missing pack_dir")
        .into_view()
        .to_owned_message();
    assert!(!missing_resp.valid);
    assert!(!missing_resp.errors.is_empty());

    // 2. Directory containing a malformed pack (unknown field) rejected via `rule_packs_dir`.
    let mut bad_dir_fields = HashMap::new();
    bad_dir_fields.insert(
        "rule_packs_dir".to_owned(),
        Value {
            kind: Some(Kind::StringValue(tmp_dir.display().to_string())),
            ..Default::default()
        },
    );
    let bad_dir_resp = client
        .validate_config(ValidateConfigRequest {
            config: MessageField::some(Struct {
                fields: bad_dir_fields.into_iter().collect(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("validate malformed dir")
        .into_view()
        .to_owned_message();
    assert!(!bad_dir_resp.valid);
    assert!(
        bad_dir_resp.errors.iter().any(|e| e.contains("typo_key")),
        "expected unknown field error, got {:?}",
        bad_dir_resp.errors
    );

    // 3. Valid directory passes deep ValidateConfig cleanly.
    let mut ok_fields = HashMap::new();
    ok_fields.insert(
        "pack_dir".to_owned(),
        Value {
            kind: Some(Kind::StringValue(packs_fixture_dir().display().to_string())),
            ..Default::default()
        },
    );
    let ok_resp = client
        .validate_config(ValidateConfigRequest {
            config: MessageField::some(Struct {
                fields: ok_fields.into_iter().collect(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("validate good dir")
        .into_view()
        .to_owned_message();
    assert!(ok_resp.valid, "errors: {:?}", ok_resp.errors);
    assert!(ok_resp.errors.is_empty());

    // 4. `rule_pack_paths` validates explicit file lists and rejects missing files.
    let mut paths_fields = HashMap::new();
    paths_fields.insert(
        "rule_pack_paths".to_owned(),
        Value {
            kind: Some(Kind::ListValue(Box::new(ListValue {
                values: vec![Value {
                    kind: Some(Kind::StringValue(
                        packs_fixture_dir()
                            .join("anime-quality.yaml")
                            .display()
                            .to_string(),
                    )),
                    ..Default::default()
                }],
                ..Default::default()
            }))),
            ..Default::default()
        },
    );
    let paths_ok = client
        .validate_config(ValidateConfigRequest {
            config: MessageField::some(Struct {
                fields: paths_fields.into_iter().collect(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("validate rule_pack_paths")
        .into_view()
        .to_owned_message();
    assert!(paths_ok.valid, "errors: {:?}", paths_ok.errors);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn title_inferred_attributes_match_rules_without_explicit_indexer_attributes() {
    let custom_pack = InlineRulePack {
        format: "yaml".to_owned(),
        content: r#"
pack_id: inferred_traits
name: Inferred Technical Traits
domain: any
rules:
  - signal_key: anime_group_hevc_flac
    tier: archival
    score_delta_hint: 25
    badges: ["Inferred Anime"]
    required_attributes:
      container: mkv
      video_codec: hevc
      resolution: 1080p
      release_group: ExampleGroup
      audio_codec: flac
      dual_audio: "true"
  - signal_key: movie_remux_hdr10_truehd
    tier: archival
    score_delta_hint: 40
    badges: ["Inferred Movie"]
    required_attributes:
      container: mkv
      resolution: 2160p
      source: remux
      hdr: hdr10
      audio_codec: truehd
      release_group: ArchivalGrp
"#
        .to_owned(),
    };

    let config = IntelRulesConfig {
        rule_packs_dir: Some(packs_fixture_dir()),
        inline_packs: vec![custom_pack],
        ..IntelRulesConfig::default()
    };
    let router = build_router(config);
    let client = ReleaseIntelligencePluginServiceClient::new(
        ServiceTransport::new(ConnectRpcService::new(router)),
        client_config(),
    );

    // Anime release with ZERO explicit attributes still matches container=mkv, video_codec=hevc, etc.
    let anime_resp = client
        .analyze_candidates(AnalyzeCandidatesRequest {
            media: MessageField::some(CanonicalRef {
                canonical_id: "01940000-0000-7000-8000-000000000010".to_owned(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
                ..Default::default()
            }),
            candidates: vec![candidate(
                "inferred-anime",
                "[ExampleGroup] Example Series - 01 [1080p HEVC 10-bit FLAC Dual-Audio].mkv",
                &[],
            )],
            ..Default::default()
        })
        .await
        .expect("analyze inferred anime")
        .into_view()
        .to_owned_message();

    assert!(
        anime_resp
            .signals
            .iter()
            .any(|s| s.signal_key == "hevc_10bit"),
        "hevc_10bit (requiring container=mkv) must match via inferred container"
    );
    assert!(
        anime_resp
            .signals
            .iter()
            .any(|s| s.signal_key == "anime_group_hevc_flac"),
        "custom inferred anime attributes rule must match"
    );

    // Movie release with ZERO explicit attributes matches both movie_archival_rules (hdr=hdr10)
    // and custom inferred attributes rule (source=remux, release_group=ArchivalGrp, audio_codec=truehd).
    let movie_resp = client
        .analyze_candidates(AnalyzeCandidatesRequest {
            media: MessageField::some(CanonicalRef {
                canonical_id: "01940000-0000-7000-8000-000000000011".to_owned(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                ..Default::default()
            }),
            candidates: vec![
                candidate(
                    "inferred-movie",
                    "Example.Film.2024.2160p.UHD.BluRay.REMUX.HDR10.TrueHD-ArchivalGrp.mkv",
                    &[],
                ),
                // Explicit attribute override (`hdr=sdr`) must win over title token `HDR10`.
                candidate(
                    "explicit-override",
                    "Example.Film.2024.2160p.UHD.BluRay.REMUX.HDR10.TrueHD-ArchivalGrp.mkv",
                    &[("hdr", "sdr")],
                ),
            ],
            ..Default::default()
        })
        .await
        .expect("analyze inferred movie")
        .into_view()
        .to_owned_message();

    let inferred_keys: Vec<&str> = movie_resp
        .signals
        .iter()
        .filter(|s| s.candidate_id == "inferred-movie")
        .map(|s| s.signal_key.as_str())
        .collect();
    assert!(inferred_keys.contains(&"uhd_remux"));
    assert!(inferred_keys.contains(&"movie_remux_hdr10_truehd"));

    assert!(
        !movie_resp
            .signals
            .iter()
            .any(|s| s.candidate_id == "explicit-override"),
        "explicit attribute hdr=sdr must override title inference"
    );
}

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
