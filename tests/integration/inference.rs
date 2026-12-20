//! Attribute inference and explicit field precedence.
use super::*;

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
