//! Typed release attributes and conservative language and quality hints.
use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;
use suyori_contracts::buffa::EnumValue;
use suyori_contracts::suyori::common::v1::{DolbyVisionProfile, HdrProfile};
use suyori_contracts::suyori::plugin::v1::ReleaseCandidate;

use super::title::{compile_static, matches_lazy};

pub(super) fn typed<'a>(c: &'a ReleaseCandidate, key: &str) -> Option<Cow<'a, str>> {
    let value = match key {
        "audio_language" | "audio_languages" if !c.audio_languages.is_empty() => {
            return Some(Cow::Owned(c.audio_languages.join(",")));
        }
        "subtitle_language" | "subtitle_languages" if !c.subtitle_languages.is_empty() => {
            return Some(Cow::Owned(c.subtitle_languages.join(",")));
        }
        "dual_audio" if !c.audio_languages.is_empty() => {
            let mut languages = c
                .audio_languages
                .iter()
                .map(|l| language_tag(l.split('-').next().unwrap_or_default()))
                .filter(|l| !l.is_empty() && l != "und");
            if languages
                .next()
                .is_some_and(|first| languages.any(|l| l != first))
            {
                "true"
            } else {
                "false"
            }
        }
        "dual_audio" if c.tags.iter().any(|t| t.eq_ignore_ascii_case("dual_audio")) => "true",
        "tag" | "tags" if !c.tags.is_empty() => {
            // Tags describe independent observations. A language tag from
            // the indexer must never hide a capture warning in the title.
            let mut tags = c.tags.join(",");
            if let Some(extra) = quality_tags(&c.title) {
                tags.push(',');
                tags.push_str(&extra);
            }
            return Some(Cow::Owned(tags));
        }
        "group" | "release_group" => c.release_group.as_deref()?,
        "revision" | "revision_tag" => c.revision_tag.as_deref()?,
        "source" | "source_tier" => c.source_tier.as_deref()?,
        "bit_depth" => return Some(Cow::Owned(c.bit_depth?.to_string())),
        "bitrate_kbps" => return Some(Cow::Owned(c.bitrate_kbps?.to_string())),
        "per_episode_size_bytes" => return Some(Cow::Owned(c.per_episode_size_bytes?.to_string())),
        "is_season_pack" => {
            if c.is_season_pack? {
                "true"
            } else {
                "false"
            }
        }
        "dv_profile" | "dolby_vision_profile" => match c.dolby_vision_profile? {
            EnumValue::Known(DolbyVisionProfile::DvOnly) => "dv_only",
            EnumValue::Known(DolbyVisionProfile::DvHdr10) => "dv_hdr10",
            _ => return None,
        },
        "hdr" | "hdr_profile"
            if matches!(
                c.dolby_vision_profile,
                Some(EnumValue::Known(
                    DolbyVisionProfile::DvOnly | DolbyVisionProfile::DvHdr10
                ))
            ) =>
        {
            "dolby_vision"
        }
        "hdr" | "hdr_profile" => match c.hdr_profile? {
            EnumValue::Known(HdrProfile::Sdr) => "sdr",
            EnumValue::Known(HdrProfile::Hdr10) => "hdr10",
            EnumValue::Known(HdrProfile::Hdr10Plus) => "hdr10_plus",
            EnumValue::Known(HdrProfile::Hlg) => "hlg",
            EnumValue::Known(HdrProfile::DolbyVision) => "dolby_vision",
            _ => return None,
        },
        _ => return None,
    };
    (!value.trim().is_empty()).then_some(Cow::Borrowed(value))
}

static DV: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(?:dovi|dv|dolby[. -]?vision|dvhe|dvh1)\b"));
static PROFILE_5: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(?:(?:p(?:rofile)?[ .-]?0?5)|(?:dvhe|dvh1)\.05)\b"));
static PROFILE_81: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bp(?:rofile)?[ .-]?0?8[.]1\b"));
static BASE_HDR10: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bhdr10\b"));

pub(super) fn vision(title: &str) -> Option<&'static str> {
    if !matches_lazy(&DV, title) {
        return None;
    }
    // A generic DV marker or profile 8 without a subprofile is inconclusive.
    if matches_lazy(&PROFILE_5, title) {
        Some("dv_only")
    } else if matches_lazy(&PROFILE_81, title) || matches_lazy(&BASE_HDR10, title) {
        Some("dv_hdr10")
    } else {
        None
    }
}

static REVISION: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)(?:\b(repack|proper)|(?:\b|[0-9])(v[2-9][0-9]*))\b"));

pub(super) fn revision(title: &str) -> Option<&str> {
    let parts = REVISION.as_ref()?.captures(title)?;
    parts.get(1).or_else(|| parts.get(2)).map(|m| m.as_str())
}

static CAM: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(?:hd[. -]?)?cam(?:rip)?\b"));
static TS: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(?:hdts|ts|tele[. -]?sync)\b"));
static HARD: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bhard[. -]?(?:coded[. -]?)?subs?(?:bed)?\b"));
static LQ: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(?:lq|low[. -]?quality)\b"));

pub(super) fn quality_tags(title: &str) -> Option<String> {
    // A transport stream file extension is not a telesync release.
    let normalized = title.trim().to_ascii_lowercase().replace('_', " ");
    let title = normalized.strip_suffix(".ts").unwrap_or(&normalized);
    let matched = [("cam", &CAM), ("ts", &TS), ("hardsub", &HARD), ("lq", &LQ)]
        .into_iter()
        .filter_map(|(name, pat)| matches_lazy(pat, title).then_some(name))
        .collect::<Vec<_>>();
    (!matched.is_empty()).then(|| matched.join(","))
}

// Only attach a language to a track type when an audio or subtitle label
// accompanies it. A title using an unqualified country code proves neither.
static TRACKS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile_static(
        r"(?i)\b((?:jpn|japanese|ja|jp|eng|english|en|deu|ger|german|de|spa|spanish|es|fra|fre|french|fr|kor|ko|zho|chi|zh)(?:[+/&](?:jpn|ja|jp|eng|en|deu|ger|de|spa|es|fra|fre|fr|kor|ko|zho|chi|zh))*)[. -]?(audio|dubs?|dubbed|subs?|subbed|subtitles?)\b",
    )
});

pub(super) fn languages(title: &str, subtitles: bool) -> Option<String> {
    let mut result = Vec::new();
    for cap in TRACKS.as_ref()?.captures_iter(title) {
        if cap[2].to_ascii_lowercase().starts_with('s') == subtitles {
            for lang in cap[1].split(['+', '/', '&']) {
                let tag = language_tag(lang);
                if !result.contains(&tag) {
                    result.push(tag);
                }
            }
        }
    }
    (!result.is_empty()).then(|| result.join(","))
}

pub(super) fn language_tag(tag: &str) -> String {
    let lower = tag.trim().to_ascii_lowercase();
    if let Some((base, region)) = lower.split_once('-') {
        return format!("{}-{region}", language_tag(base));
    }
    match lower.as_str() {
        "eng" | "english" => "en",
        "jp" | "jpn" | "japanese" => "ja",
        "deu" | "ger" | "german" => "de",
        "fre" | "fra" | "french" => "fr",
        "spa" | "spanish" => "es",
        "kor" => "ko",
        "chi" | "zho" => "zh",
        _ => return lower,
    }
    .into()
}
