//! Cross-domain corpus and typed release signal semantics.
use suyori_contracts::suyori::common::v1::{DolbyVisionProfile, MediaDomain};
use suyori_contracts::suyori::plugin::v1::{CandidateSignal, ReleaseCandidate};
use suyori_plugin_intel_rules::attributes::resolve_candidate_attribute as attribute;
use suyori_plugin_intel_rules::{InlineRulePack, RulePackStore};

const ANIME: MediaDomain = MediaDomain::MEDIA_DOMAIN_ANIME;
const MOVIE: MediaDomain = MediaDomain::MEDIA_DOMAIN_MOVIE;
const SHOW: MediaDomain = MediaDomain::MEDIA_DOMAIN_SHOW;

fn title(name: &str) -> ReleaseCandidate {
    ReleaseCandidate {
        candidate_id: "release".into(),
        title: name.into(),
        ..Default::default()
    }
}

fn inline(text: &str) -> InlineRulePack {
    InlineRulePack {
        format: "yaml".into(),
        content: text.into(),
    }
}

fn packs() -> RulePackStore {
    RulePackStore::load(
        None,
        &[
            inline(include_str!("../packs/quality_balanced.yaml")),
            inline(include_str!("../packs/anime_preservation.yaml")),
            inline(include_str!("../packs/tv_safe_hdr.yaml")),
        ],
    )
    .unwrap()
}

fn hints(items: &[CandidateSignal]) -> Vec<(&str, i32)> {
    items
        .iter()
        .map(|item| (item.signal_key.as_str(), item.score_delta_hint))
        .collect()
}

#[test]
fn vision_requires_positive_evidence_of_the_base_layer() {
    let rules = packs();
    for (name, expected) in [
        ("Feature.DV.P5.WEB-DL.mkv", "tv_dv_only"),
        ("Feature.2160p.dvhe.05.06.mp4", "tv_dv_only"),
        ("Example S01E02 Dolby Vision Profile 5", "tv_dv_only"),
        ("Feature.DoVi.P8.1.Remux.mkv", "tv_dv_hdr10"),
        ("Feature Dolby-Vision HDR10+", "tv_dv_hdr10"),
        ("Series_S02E01_DV_HDR10", "tv_dv_hdr10"),
        ("Feature.2160p.HDR10.mkv", "tv_hdr10"),
    ] {
        let items = rules.analyze(MOVIE.into(), &[title(name)]);
        assert_eq!(items.len(), 1, "{name}");
        assert_eq!(items[0].signal_key, expected, "{name}");
        assert!(!items[0].badges.is_empty());
    }
    for name in [
        "Film DV",
        "Film DV P8",
        "Film Dolby Vision P8.4",
        "Film 8.1",
        "DVD Rip",
    ] {
        assert!(
            rules.analyze(SHOW.into(), &[title(name)]).is_empty(),
            "{name}"
        );
    }
    let mut release = title("Feature.DV.P5");
    release.dolby_vision_profile = Some(DolbyVisionProfile::DvHdr10.into());
    assert_eq!(
        hints(&rules.analyze(SHOW.into(), &[release])),
        [("tv_dv_hdr10", 14)]
    );
}

#[test]
fn capture_subtitle_and_revision_boundaries() {
    let rules = packs();
    for (name, key, score) in [
        ("Feature.HDCAM.1080p", "quality_capture", -150),
        ("Feature.[CAMRip]", "quality_capture", -150),
        ("Show.S01E04.TS.720p.mkv", "quality_capture", -150),
        ("Show.S01E04.HDTS", "quality_capture", -150),
        ("Film.2020.Telesync", "quality_capture", -150),
        ("Film.2020.LQ", "quality_low", -60),
        ("Feature [low_quality]", "quality_low", -60),
        ("Feature Hard-coded Subs", "quality_hardsub", -40),
        ("Feature.Hardsubbed.mp4", "quality_hardsub", -40),
        ("Example.S01E04v2.720p", "quality_revision", 8),
        ("Example - 03V3 [1080p]", "quality_revision", 8),
        ("Example.Final.REPACK", "quality_revision", 8),
        ("Example.2021.PROPER", "quality_revision", 8),
    ] {
        assert_eq!(
            hints(&rules.analyze(SHOW.into(), &[title(name)])),
            [(key, score)],
            "{name}"
        );
    }
    for name in [
        "Example.S01E01.ts",
        "Camera.S01E01.DTS.mkv",
        "The.Property",
        "Example.AV2",
        "Example v1",
    ] {
        assert!(
            rules.analyze(MOVIE.into(), &[title(name)]).is_empty(),
            "{name}"
        );
    }
}

#[test]
fn distinguish_audio_subtitles_and_missing_languages() {
    let rules = packs();
    let release = title("[Group] Example - 07v2 [JPN+ENG Audio] [English Subs]");
    assert_eq!(
        attribute(&release, "audio_languages").as_deref(),
        Some("ja,en")
    );
    let result = rules.analyze(ANIME.into(), std::slice::from_ref(&release));
    assert_eq!(
        hints(&result),
        [
            ("preservation_japanese", 16),
            ("preservation_english_subs", 10),
            ("preservation_dual", 5),
            ("preservation_revision", 4),
            ("quality_revision", 8),
        ]
    );
    assert_eq!(
        hints(&rules.analyze(MOVIE.into(), &[release])),
        [("quality_revision", 8)]
    );
    for name in ["[ENG] Example JPN", "Example EN Dub [JA Sub]", "Unknown"] {
        assert!(rules.analyze(ANIME.into(), &[title(name)]).is_empty());
    }
    let mut c = title("Show JPN Audio English Subs");
    c.audio_languages = vec!["ENG".into(), "en".into(), "und".into()];
    c.subtitle_languages = vec!["fr".into(), "ja".into()];
    assert!(
        rules
            .analyze(ANIME.into(), std::slice::from_ref(&c))
            .is_empty()
    );
    c.audio_languages.push("JPN".into());
    c.subtitle_languages.push("en".into());
    assert_eq!(
        hints(&rules.analyze(ANIME.into(), &[c])),
        [
            ("preservation_japanese", 16),
            ("preservation_english_subs", 10),
            ("preservation_dual", 5)
        ]
    );
}

#[test]
fn typed_group_revision_and_tags_override_title_fallbacks() {
    let rules = RulePackStore::load(
        None,
        &[inline(
            r#"
pack_id: groups
name: Release tiers
rules:
  - signal_key: preferred
    tier: primary
    score_delta_hint: 20
    attribute_choices: {release_group: [Studio, Collective]}
    required_attributes: {revision_tag: v2}
  - signal_key: avoid
    required_attributes: {tag: hardsub}
"#,
        )],
    )
    .unwrap();
    let mut c = title("[Other] Example - 05v3");
    c.release_group = Some("studio".into());
    c.revision_tag = Some("v2".into());
    c.tags = vec!["dual_audio".into(), "hardsub".into()];
    let signals = rules.analyze(ANIME.into(), &[c]);
    assert_eq!(signals[0].tier, "primary");
    assert_eq!(hints(&signals), [("preferred", 20), ("avoid", 0)]);
}

#[test]
fn range_limits_are_inclusive_and_unknowns_never_use_the_total_pack_size() {
    let rules = packs();
    let mut c = title("Series.S01.1080p");
    c.size_bytes = 1024 * 1024 * 1024;
    c.is_season_pack = Some(true);
    for (bytes, rate, accepted) in [
        (None, Some(4000), false),
        (Some(314572800), None, false),
        (Some(314572800), Some(1500), true),
        (Some(4294967296), Some(18000), true),
        (Some(4294967297), Some(1500), false),
        (Some(314572799), Some(1500), false),
        (Some(314572800), Some(18001), false),
        (Some(314572800), Some(1499), false),
    ] {
        c.per_episode_size_bytes = bytes;
        c.bitrate_kbps = rate;
        let out = rules.analyze(SHOW.into(), std::slice::from_ref(&c));
        assert_eq!(!out.is_empty(), accepted, "{bytes:?} {rate:?}");
        if accepted {
            assert_eq!(hints(&out), [("quality_episode", 6)]);
        }
    }
}

#[test]
fn malformed_and_unbounded_ranges_are_rejected_during_loading() {
    for band in [
        "{}",
        "{unknown: {min: 1}}",
        "{bitrate_kbps: {}}",
        "{bitrate_kbps: {min: 0}}",
        "{bitrate_kbps: {max: 4294967296}}",
        "{bitrate_kbps: {max: 3, min: 4}}",
        "{per_episode_size_bytes: {min: -1}}",
        "{per_episode_size_bytes: {limit: 1}}",
    ] {
        let body = format!(
            "pack_id: example\nname: Example\nrules:\n  - signal_key: size\n    numeric_ranges: {band}\n"
        );
        assert!(
            RulePackStore::load(None, &[inline(&body)]).is_err(),
            "{band}"
        );
    }
}

#[test]
fn independent_tags_and_regional_languages_do_not_mask_warnings() {
    let rules = packs();
    let mut item = title("Example - 04 [CAM]");
    item.tags = vec!["dual_audio".into()];
    item.subtitle_languages = vec!["en-GB".into()];
    assert_eq!(
        hints(&rules.analyze(ANIME.into(), std::slice::from_ref(&item))),
        [
            ("preservation_english_subs", 10),
            ("preservation_dual", 5),
            ("quality_capture", -150)
        ]
    );
    item.audio_languages = vec!["en-US".into(), "eng-GB".into()];
    assert_eq!(
        hints(&rules.analyze(ANIME.into(), &[item])),
        [("preservation_english_subs", 10), ("quality_capture", -150)]
    );
}
