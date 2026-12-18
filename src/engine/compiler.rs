//! Strict schema deserialization and linear-time regex compilation for declarative rule packs.

use std::collections::BTreeMap;

use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use suyori_contracts::suyori::common::v1::MediaDomain;
use suyori_contracts::suyori::plugin::v1::ReleaseCandidate;

use crate::IntelRulesError;
use crate::attributes::resolve_candidate_attribute;
use crate::engine::CompiledRulePack;

const MAX_REGEX_SIZE_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    signal_key: String,
    #[serde(default)]
    tier: String,
    #[serde(default)]
    score_delta_hint: i32,
    #[serde(default)]
    badges: Vec<String>,
    #[serde(default)]
    match_all_regex: Vec<String>,
    #[serde(default)]
    match_any_regex: Vec<String>,
    #[serde(default)]
    exclude_regex: Vec<String>,
    #[serde(default)]
    required_attributes: BTreeMap<String, String>,
    #[serde(default)]
    metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRulePack {
    pack_id: String,
    name: String,
    #[serde(default)]
    revision: String,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledRule {
    pub(crate) signal_key: String,
    pub(crate) tier: String,
    pub(crate) score_delta_hint: i32,
    pub(crate) badges: Vec<String>,
    match_all_regex: Vec<Regex>,
    match_any_regex: Vec<Regex>,
    exclude_regex: Vec<Regex>,
    required_attributes: BTreeMap<String, String>,
    pub(crate) metadata: BTreeMap<String, String>,
}

impl CompiledRule {
    pub(crate) fn matches(&self, candidate: &ReleaseCandidate) -> bool {
        let title = candidate.title.as_str();

        if self.exclude_regex.iter().any(|re| re.is_match(title)) {
            return false;
        }
        if !self.match_all_regex.iter().all(|re| re.is_match(title)) {
            return false;
        }
        if !self.match_any_regex.is_empty()
            && !self.match_any_regex.iter().any(|re| re.is_match(title))
        {
            return false;
        }

        for (req_key, req_val) in &self.required_attributes {
            let actual = resolve_candidate_attribute(candidate, req_key);
            match actual {
                Some(v) if v.trim().eq_ignore_ascii_case(req_val.trim()) => {}
                _ => return false,
            }
        }

        true
    }
}

pub(crate) fn normalize_format(raw: &str) -> Result<&'static str, IntelRulesError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "yaml" | "yml" => Ok("yaml"),
        "json" => Ok("json"),
        other => Err(IntelRulesError::RulePack(format!(
            "unsupported rule pack format `{other}` (expected `yaml` or `json`)"
        ))),
    }
}

pub(crate) fn compile_pack(
    raw_bytes: &[u8],
    format: &'static str,
    source_label: &str,
) -> Result<CompiledRulePack, IntelRulesError> {
    let raw_pack: RawRulePack = match format {
        "yaml" => serde_norway::from_slice(raw_bytes).map_err(|err| {
            IntelRulesError::RulePack(format!("failed to parse YAML pack `{source_label}`: {err}"))
        })?,
        "json" => serde_json::from_slice(raw_bytes).map_err(|err| {
            IntelRulesError::RulePack(format!("failed to parse JSON pack `{source_label}`: {err}"))
        })?,
        _ => {
            return Err(IntelRulesError::RulePack(format!(
                "unsupported format `{format}` for `{source_label}`"
            )));
        }
    };

    let pack_id = raw_pack.pack_id.trim().to_owned();
    if pack_id.is_empty() {
        return Err(IntelRulesError::RulePack(format!(
            "pack `{source_label}` must declare a non-empty pack_id"
        )));
    }
    let name = raw_pack.name.trim().to_owned();
    if name.is_empty() {
        return Err(IntelRulesError::RulePack(format!(
            "pack `{pack_id}` must declare a non-empty name"
        )));
    }

    let revision = if raw_pack.revision.trim().is_empty() {
        compute_sha256_revision(raw_bytes)
    } else {
        raw_pack.revision.trim().to_owned()
    };

    let domain = parse_domain(raw_pack.domain.as_deref())?;

    let mut rules = Vec::with_capacity(raw_pack.rules.len());
    for (idx, raw_rule) in raw_pack.rules.into_iter().enumerate() {
        let signal_key = raw_rule.signal_key.trim().to_owned();
        if signal_key.is_empty() {
            return Err(IntelRulesError::RulePack(format!(
                "pack `{pack_id}` rule[{idx}] must declare a non-empty signal_key"
            )));
        }
        if raw_rule.match_all_regex.is_empty()
            && raw_rule.match_any_regex.is_empty()
            && raw_rule.required_attributes.is_empty()
        {
            return Err(IntelRulesError::RulePack(format!(
                "pack `{pack_id}` rule `{signal_key}` must specify at least one matcher \
                 (match_all_regex, match_any_regex, or required_attributes)"
            )));
        }

        let match_all_regex = compile_regex_list(&raw_rule.match_all_regex, &pack_id, &signal_key)?;
        let match_any_regex = compile_regex_list(&raw_rule.match_any_regex, &pack_id, &signal_key)?;
        let exclude_regex = compile_regex_list(&raw_rule.exclude_regex, &pack_id, &signal_key)?;

        rules.push(CompiledRule {
            signal_key,
            tier: raw_rule.tier.trim().to_owned(),
            score_delta_hint: raw_rule.score_delta_hint,
            badges: raw_rule.badges,
            match_all_regex,
            match_any_regex,
            exclude_regex,
            required_attributes: raw_rule.required_attributes,
            metadata: raw_rule.metadata,
        });
    }

    Ok(CompiledRulePack::new(
        pack_id,
        name,
        revision,
        domain,
        format.to_owned(),
        raw_bytes.to_vec(),
        rules,
    ))
}

fn compile_regex_list(
    patterns: &[String],
    pack_id: &str,
    signal_key: &str,
) -> Result<Vec<Regex>, IntelRulesError> {
    let mut compiled = Vec::with_capacity(patterns.len());
    for pat in patterns {
        let re = RegexBuilder::new(pat)
            .size_limit(MAX_REGEX_SIZE_BYTES)
            .build()
            .map_err(|err| {
                IntelRulesError::RulePack(format!(
                    "pack `{pack_id}` rule `{signal_key}` invalid regex `{pat}`: {err}"
                ))
            })?;
        compiled.push(re);
    }
    Ok(compiled)
}

fn parse_domain(raw: Option<&str>) -> Result<MediaDomain, IntelRulesError> {
    let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED);
    };
    match value.to_ascii_lowercase().as_str() {
        "any" | "all" | "unspecified" | "media_domain_unspecified" => {
            Ok(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED)
        }
        "anime" | "media_domain_anime" => Ok(MediaDomain::MEDIA_DOMAIN_ANIME),
        "show" | "tv" | "series" | "media_domain_show" => Ok(MediaDomain::MEDIA_DOMAIN_SHOW),
        "movie" | "film" | "media_domain_movie" => Ok(MediaDomain::MEDIA_DOMAIN_MOVIE),
        other => Err(IntelRulesError::RulePack(format!(
            "unsupported domain `{other}` (expected `anime`, `show`, `movie`, or `any`)"
        ))),
    }
}

fn compute_sha256_revision(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(7 + digest.len() * 2);
    hex.push_str("sha256:");
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}
