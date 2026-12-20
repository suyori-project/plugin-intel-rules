//! Resolve release metadata once per requested attribute and candidate.
mod release;
mod title;

use std::borrow::Cow;
use std::collections::HashMap;

use suyori_contracts::suyori::plugin::v1::ReleaseCandidate;

/// Resolve a candidate attribute. Prefer typed release fields, then explicit
/// indexer attributes and finally title hints. Lists use comma separators.
pub fn resolve_candidate_attribute<'a>(
    candidate: &'a ReleaseCandidate,
    req_key: &str,
) -> Option<Cow<'a, str>> {
    let norm_key = req_key.trim().to_ascii_lowercase();
    if let Some(typed) = release::typed(candidate, &norm_key) {
        return Some(typed);
    }
    if let Some(explicit) = lookup_explicit_attribute(candidate, &norm_key) {
        if norm_key == "resolution"
            && !explicit.is_empty()
            && explicit.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(Cow::Owned(format!("{explicit}p")));
        }
        return Some(Cow::Borrowed(explicit));
    }
    title::infer_attribute(candidate, &norm_key)
}

fn lookup_explicit_attribute<'a>(
    candidate: &'a ReleaseCandidate,
    norm_key: &str,
) -> Option<&'a str> {
    let aliases: &[&str] = match norm_key {
        "hdr" | "hdr_profile" => &["hdr", "hdr_profile"],
        "source" | "source_tier" => &["source", "source_tier"],
        "release_group" | "group" => &["release_group", "group"],
        "revision_tag" | "revision" => &["revision_tag", "revision"],
        "dolby_vision_profile" | "dv_profile" => &["dolby_vision_profile", "dv_profile"],
        "audio_languages" | "audio_language" => &["audio_languages", "audio_language"],
        "subtitle_languages" | "subtitle_language" => &["subtitle_languages", "subtitle_language"],
        "tags" | "tag" => &["tags", "tag"],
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
            .filter(|(k, _)| k.eq_ignore_ascii_case(alias))
            .min_by_key(|(key, _)| *key)
        {
            return Some(val.as_str());
        }
    }
    None
}

/// A request-local cache. Multiple packs often ask about the same title.
#[derive(Default)]
pub(crate) struct Attributes<'a>(HashMap<String, Option<Cow<'a, str>>>);

impl<'a> Attributes<'a> {
    pub(crate) fn matches(
        &mut self,
        candidate: &'a ReleaseCandidate,
        key: &str,
        choices: &[String],
    ) -> bool {
        let normalized = key.trim().to_ascii_lowercase();
        let actual = self
            .0
            .entry(normalized.clone())
            .or_insert_with(|| resolve_candidate_attribute(candidate, &normalized));
        let Some(actual) = actual.as_deref() else {
            return false;
        };
        match normalized.as_str() {
            "audio_languages" | "audio_language" | "subtitle_languages" | "subtitle_language" => {
                actual
                    .split([',', '+', '/', ' '])
                    .filter(|tag| !tag.is_empty())
                    .any(|tag| {
                        let actual = release::language_tag(tag);
                        choices.iter().any(|v| {
                            let target = release::language_tag(v);
                            actual == target
                                || actual
                                    .split_once('-')
                                    .is_some_and(|(lang, _)| lang == target)
                        })
                    })
            }
            "tag" | "tags" => actual.split([',', ' ']).any(|tag| {
                choices
                    .iter()
                    .any(|v| tag.trim().eq_ignore_ascii_case(v.trim()))
            }),
            _ => choices
                .iter()
                .any(|v| actual.trim().eq_ignore_ascii_case(v.trim())),
        }
    }
}
