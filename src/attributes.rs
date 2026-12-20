//! Deterministic, linear-time candidate attribute resolution combining explicit indexer
//! `attributes` with release-title inference.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use suyori_contracts::suyori::plugin::v1::ReleaseCandidate;

const MAX_INFER_REGEX_BYTES: usize = 1 << 18;

fn compile_static(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern)
        .size_limit(MAX_INFER_REGEX_BYTES)
        .build()
        .ok()
}

fn matches_lazy(re: &LazyLock<Option<Regex>>, haystack: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(haystack))
}

static RE_CONTAINER_MKV: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(mkv|matroska)\b"));
static RE_CONTAINER_MP4: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(mp4|m4v)\b"));
static RE_CONTAINER_WEBM: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bwebm\b"));
static RE_CONTAINER_AVI: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bavi\b"));

static RE_VIDEO_AV1: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bav1\b"));
static RE_VIDEO_HEVC: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(hevc|x265|h\.?265)\b"));
static RE_VIDEO_H264: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(avc|x264|h\.?264)\b"));
static RE_VIDEO_VP9: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bvp9\b"));
static RE_VIDEO_MPEG2: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bmpeg2\b"));

static RE_RES_2160: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(2160p|4k|uhd|3840x2160)\b"));
static RE_RES_1440: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\b1440p\b"));
static RE_RES_1080: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(1080p|1080i|fhd|1920x1080)\b"));
static RE_RES_720: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(720p|1280x720)\b"));
static RE_RES_576: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\b576p\b"));
static RE_RES_480: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\b480p\b"));

static RE_SRC_REMUX: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(bd)?remux\b"));
static RE_SRC_BLURAY: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(blu[-_. ]?ray|bdrip|brrip|bdmv)\b"));
static RE_SRC_WEBDL: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bweb[-_. ]?dl\b"));
static RE_SRC_WEBRIP: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bweb[-_. ]?rip\b"));
static RE_SRC_HDTV: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bhdtv\b"));
static RE_SRC_DVD: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bdvd(rip)?\b"));
static RE_SRC_CAM: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(cam|camrip|telesync|hdts)\b"));

static RE_HDR_DV: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(dolby[-_. ]?vision|dovi|dv)\b"));
static RE_HDR10_PLUS: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)(hdr10\+|hdr10[-_. ]?plus)"));
static RE_HDR10: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bhdr(10)?\b"));
static RE_SDR: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bsdr\b"));
static RE_HDR_HLG: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bhlg\b"));

static RE_DUAL_AUDIO: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(dual[-_. ]?audio|multi[-_. ]?audio)\b"));
static RE_DUB_ONLY: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bdub[-_. ]?only\b"));

static RE_AUDIO_TRUEHD: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\btrue[-. ]?hd(?:[257]\.1)?\b"));
static RE_AUDIO_MASTER: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\bdts[-. ]?hd[-. ]?ma(?:[257]\.1)?\b"));
static RE_AUDIO_DTSHD: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(dts[-_. ]?hd(?:[-_. ]?ma)?|dtshd)\b"));
static RE_AUDIO_DTS: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bdts\b"));
static RE_AUDIO_FLAC: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bflac\b"));
static RE_AUDIO_OPUS: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\bopus\b"));
static RE_AUDIO_EAC3: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(?:(?:e-?ac-?3|ddp)(?:[257]\.\d)?\b|dd\+)"));
static RE_AUDIO_AC3: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(ac-?3|ac3|dd5\.?1)\b"));
static RE_AUDIO_AAC: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\baac(?:[257]\.\d)?\b"));

static RE_BIT_10: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_static(r"(?i)\b(10[-_. ]?bit|hi10p?|main10)\b"));
static RE_BIT_8: LazyLock<Option<Regex>> = LazyLock::new(|| compile_static(r"(?i)\b8[-_. ]?bit\b"));

/// Resolve a candidate attribute value for `req_key`, preferring explicit `candidate.attributes`
/// (with canonical aliases) and falling back to deterministic inference from `candidate.title`.
pub fn resolve_candidate_attribute<'a>(
    candidate: &'a ReleaseCandidate,
    req_key: &str,
) -> Option<Cow<'a, str>> {
    let norm_key = req_key.trim().to_ascii_lowercase();
    if let Some(explicit) = lookup_explicit_attribute(candidate, &norm_key) {
        if norm_key == "resolution" && explicit.bytes().all(|b| b.is_ascii_digit()) {
            return Some(Cow::Owned(format!("{explicit}p")));
        }
        return Some(Cow::Borrowed(explicit));
    }
    infer_attribute(candidate, &norm_key)
}

fn lookup_explicit_attribute<'a>(
    candidate: &'a ReleaseCandidate,
    norm_key: &str,
) -> Option<&'a str> {
    let aliases: &[&str] = match norm_key {
        "hdr" | "hdr_profile" => &["hdr", "hdr_profile"],
        "release_group" | "group" => &["release_group", "group"],
        "resolution" => &["resolution", "height"],
        "height" => &["height"],
        _ => &[norm_key],
    };

    for alias in aliases {
        if let Some(val) = candidate.attributes.get(*alias) {
            return Some(val.as_str());
        }
        if let Some((_, val)) = candidate
            .attributes
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(alias))
        {
            return Some(val.as_str());
        }
    }
    None
}

fn infer_attribute<'a>(candidate: &'a ReleaseCandidate, norm_key: &str) -> Option<Cow<'a, str>> {
    if matches!(norm_key, "release_group" | "group") {
        return infer_release_group(&candidate.title).map(Cow::Borrowed);
    }
    let normalized;
    let title = if candidate.title.contains('_') {
        normalized = candidate.title.replace('_', " ");
        normalized.as_str()
    } else {
        candidate.title.as_str()
    };
    match norm_key {
        "container" => infer_container(title).map(Cow::Borrowed),
        "video_codec" => infer_video_codec(title).map(Cow::Borrowed),
        "resolution" => infer_resolution(title).map(|(res, _)| Cow::Borrowed(res)),
        "height" => infer_resolution(title).map(|(_, h)| Cow::Borrowed(h)),
        "source" => infer_source(title).map(Cow::Borrowed),
        "hdr" | "hdr_profile" => infer_hdr(title).map(Cow::Borrowed),
        "dual_audio" => Some(Cow::Borrowed(infer_dual_audio(candidate, title))),
        "audio_codec" => infer_audio_codec(title).map(Cow::Borrowed),
        "bit_depth" => infer_bit_depth(title).map(Cow::Borrowed),
        _ => None,
    }
}

fn infer_container(title: &str) -> Option<&'static str> {
    let lower = title.trim().to_ascii_lowercase();
    if lower.ends_with(".mkv") {
        return Some("mkv");
    }
    if lower.ends_with(".mp4") || lower.ends_with(".m4v") {
        return Some("mp4");
    }
    if lower.ends_with(".webm") {
        return Some("webm");
    }
    if lower.ends_with(".avi") {
        return Some("avi");
    }
    if lower.ends_with(".m2ts") {
        return Some("m2ts");
    }
    if lower.ends_with(".ts") {
        return Some("ts");
    }
    if matches_lazy(&RE_CONTAINER_MKV, title) {
        Some("mkv")
    } else if matches_lazy(&RE_CONTAINER_MP4, title) {
        Some("mp4")
    } else if matches_lazy(&RE_CONTAINER_WEBM, title) {
        Some("webm")
    } else if matches_lazy(&RE_CONTAINER_AVI, title) {
        Some("avi")
    } else {
        None
    }
}

fn infer_video_codec(title: &str) -> Option<&'static str> {
    if matches_lazy(&RE_VIDEO_AV1, title) {
        Some("av1")
    } else if matches_lazy(&RE_VIDEO_HEVC, title) {
        Some("hevc")
    } else if matches_lazy(&RE_VIDEO_H264, title) {
        Some("h264")
    } else if matches_lazy(&RE_VIDEO_VP9, title) {
        Some("vp9")
    } else if matches_lazy(&RE_VIDEO_MPEG2, title) {
        Some("mpeg2")
    } else {
        None
    }
}

fn infer_resolution(title: &str) -> Option<(&'static str, &'static str)> {
    if matches_lazy(&RE_RES_2160, title) {
        Some(("2160p", "2160"))
    } else if matches_lazy(&RE_RES_1440, title) {
        Some(("1440p", "1440"))
    } else if matches_lazy(&RE_RES_1080, title) {
        Some(("1080p", "1080"))
    } else if matches_lazy(&RE_RES_720, title) {
        Some(("720p", "720"))
    } else if matches_lazy(&RE_RES_576, title) {
        Some(("576p", "576"))
    } else if matches_lazy(&RE_RES_480, title) {
        Some(("480p", "480"))
    } else {
        None
    }
}

fn infer_source(title: &str) -> Option<&'static str> {
    if matches_lazy(&RE_SRC_REMUX, title) {
        Some("remux")
    } else if matches_lazy(&RE_SRC_BLURAY, title) {
        Some("bluray")
    } else if matches_lazy(&RE_SRC_WEBDL, title) {
        Some("web-dl")
    } else if matches_lazy(&RE_SRC_WEBRIP, title) {
        Some("webrip")
    } else if matches_lazy(&RE_SRC_HDTV, title) {
        Some("hdtv")
    } else if matches_lazy(&RE_SRC_DVD, title) {
        Some("dvd")
    } else if matches_lazy(&RE_SRC_CAM, title) {
        Some("cam")
    } else {
        None
    }
}

fn infer_hdr(title: &str) -> Option<&'static str> {
    if matches_lazy(&RE_HDR_DV, title) {
        Some("dolby_vision")
    } else if matches_lazy(&RE_HDR10_PLUS, title) {
        Some("hdr10_plus")
    } else if matches_lazy(&RE_HDR10, title) {
        Some("hdr10")
    } else if matches_lazy(&RE_HDR_HLG, title) {
        Some("hlg")
    } else if matches_lazy(&RE_SDR, title) {
        Some("sdr")
    } else {
        None
    }
}

fn infer_dual_audio(candidate: &ReleaseCandidate, title: &str) -> &'static str {
    if matches_lazy(&RE_DUB_ONLY, title) {
        return "false";
    }
    if matches_lazy(&RE_DUAL_AUDIO, title) || {
        let mut langs = candidate
            .languages
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("und"));
        langs
            .next()
            .is_some_and(|first| langs.any(|l| !l.eq_ignore_ascii_case(first)))
    } {
        "true"
    } else {
        "false"
    }
}

fn infer_audio_codec(title: &str) -> Option<&'static str> {
    if matches_lazy(&RE_AUDIO_TRUEHD, title) {
        Some("truehd")
    } else if matches_lazy(&RE_AUDIO_MASTER, title) {
        Some("dts-hd-ma")
    } else if matches_lazy(&RE_AUDIO_DTSHD, title) {
        Some("dts-hd")
    } else if matches_lazy(&RE_AUDIO_DTS, title) {
        Some("dts")
    } else if matches_lazy(&RE_AUDIO_FLAC, title) {
        Some("flac")
    } else if matches_lazy(&RE_AUDIO_OPUS, title) {
        Some("opus")
    } else if matches_lazy(&RE_AUDIO_EAC3, title) {
        Some("eac3")
    } else if matches_lazy(&RE_AUDIO_AC3, title) {
        Some("ac3")
    } else if matches_lazy(&RE_AUDIO_AAC, title) {
        Some("aac")
    } else {
        None
    }
}

fn infer_bit_depth(title: &str) -> Option<&'static str> {
    if matches_lazy(&RE_BIT_10, title) {
        Some("10")
    } else if matches_lazy(&RE_BIT_8, title) {
        Some("8")
    } else {
        None
    }
}

fn infer_release_group(title: &str) -> Option<&str> {
    let trimmed = title.trim();
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some(group) = rest.split_once(']').map(|(name, _)| name.trim())
        && !group.is_empty()
        && group.len() <= 40
        && !group.chars().all(|c| c.is_ascii_digit())
    {
        return Some(group);
    }

    let stem = strip_known_extension(trimmed);
    let (_, tail) = stem.rsplit_once('-')?;
    let candidate = tail.trim();
    if candidate.len() < 2
        || candidate.len() > 32
        || !candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        || candidate.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }

    let lower = candidate.to_ascii_lowercase();
    const NON_GROUP_TOKENS: &[&str] = &[
        "dl", "rip", "ray", "bit", "audio", "only", "hd", "ma", "ac3", "eac3", "aac", "flac",
        "opus", "hdr", "hdr10", "sdr", "x264", "x265", "h264", "h265", "hevc", "av1", "web",
        "bluray", "remux", "repack", "proper", "internal", "dub", "sub", "multi", "dual",
    ];
    if NON_GROUP_TOKENS.contains(&lower.as_str()) {
        return None;
    }
    Some(candidate)
}

fn strip_known_extension(title: &str) -> &str {
    const EXTS: &[&str] = &[
        ".mkv", ".mp4", ".m4v", ".webm", ".avi", ".m2ts", ".ts", ".nzb", ".torrent",
    ];
    let lower = title.to_ascii_lowercase();
    for ext in EXTS {
        if lower.ends_with(ext) {
            return &title[..title.len().saturating_sub(ext.len())];
        }
    }
    title
}
