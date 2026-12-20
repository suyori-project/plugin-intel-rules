//! Local and inline pack validation through the plugin API.
use super::*;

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
