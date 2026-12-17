//! Declarative YAML/JSON rule-pack parser, compiler, and candidate evaluator.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use suyori_contracts::buffa::EnumValue;
use suyori_contracts::suyori::common::v1::MediaDomain;
use suyori_contracts::suyori::plugin::v1::{CandidateSignal, ReleaseCandidate, RulePackDescriptor};

use crate::IntelRulesError;
use crate::config::InlineRulePack;

const MAX_REGEX_SIZE_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Deserialize)]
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
struct CompiledRule {
    signal_key: String,
    tier: String,
    score_delta_hint: i32,
    badges: Vec<String>,
    match_all_regex: Vec<Regex>,
    match_any_regex: Vec<Regex>,
    exclude_regex: Vec<Regex>,
    required_attributes: BTreeMap<String, String>,
    metadata: BTreeMap<String, String>,
}

impl CompiledRule {
    fn matches(&self, candidate: &ReleaseCandidate) -> bool {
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
            let actual = candidate.attributes.get(req_key).or_else(|| {
                candidate
                    .attributes
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(req_key))
                    .map(|(_, v)| v)
            });
            match actual {
                Some(v) if v.trim().eq_ignore_ascii_case(req_val.trim()) => {}
                _ => return false,
            }
        }

        true
    }
}

/// A compiled declarative rule pack ready for candidate evaluation and raw pack serving.
#[derive(Debug, Clone)]
pub struct CompiledRulePack {
    pack_id: String,
    name: String,
    revision: String,
    domain: MediaDomain,
    format: String,
    raw_bytes: Vec<u8>,
    rules: Vec<CompiledRule>,
}

impl CompiledRulePack {
    /// Protobuf descriptor summarizing this rule pack.
    pub fn descriptor(&self) -> RulePackDescriptor {
        RulePackDescriptor {
            pack_id: self.pack_id.clone(),
            name: self.name.clone(),
            revision: self.revision.clone(),
            domain: EnumValue::from(self.domain),
            ..Default::default()
        }
    }

    /// Serialization format (`"yaml"` or `"json"`).
    pub fn format(&self) -> &str {
        &self.format
    }

    /// Raw source bytes returned by `FetchRulePack`.
    pub fn raw_bytes(&self) -> &[u8] {
        &self.raw_bytes
    }

    /// Number of compiled rules in this pack.
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    fn applies_to_domain(&self, domain: EnumValue<MediaDomain>) -> bool {
        self.domain == MediaDomain::MEDIA_DOMAIN_UNSPECIFIED
            || domain == EnumValue::from(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED)
            || EnumValue::from(self.domain) == domain
    }
}

/// Immutable store of compiled declarative rule packs loaded at plugin startup.
#[derive(Debug, Clone, Default)]
pub struct RulePackStore {
    packs: BTreeMap<String, CompiledRulePack>,
}

impl RulePackStore {
    /// Load and compile all rule packs from an optional directory and optional inline packs.
    pub fn load(
        dir: Option<&Path>,
        inline_packs: &[InlineRulePack],
    ) -> Result<Self, IntelRulesError> {
        let mut packs: BTreeMap<String, CompiledRulePack> = BTreeMap::new();

        if let Some(dir_path) = dir {
            let mut files = collect_pack_files(dir_path)?;
            files.sort();
            for file in files {
                let format = detect_format(&file)?;
                let raw_bytes = std::fs::read(&file).map_err(|err| {
                    IntelRulesError::RulePack(format!(
                        "failed to read rule pack `{}`: {err}",
                        file.display()
                    ))
                })?;
                let compiled = compile_pack(&raw_bytes, format, &file.display().to_string())?;
                insert_unique(&mut packs, compiled)?;
            }
        }

        for (idx, inline) in inline_packs.iter().enumerate() {
            let norm_fmt = normalize_format(&inline.format)?;
            let label = format!("inline[{idx}]");
            let compiled = compile_pack(inline.content.as_bytes(), norm_fmt, &label)?;
            insert_unique(&mut packs, compiled)?;
        }

        Ok(Self { packs })
    }

    /// Return all rule pack descriptors sorted deterministically by `pack_id`.
    pub fn list_descriptors(&self) -> Vec<RulePackDescriptor> {
        self.packs
            .values()
            .map(CompiledRulePack::descriptor)
            .collect()
    }

    /// Look up a compiled rule pack by `pack_id`.
    pub fn get(&self, pack_id: &str) -> Option<&CompiledRulePack> {
        self.packs.get(pack_id)
    }

    /// Total number of loaded rule packs.
    pub fn pack_count(&self) -> usize {
        self.packs.len()
    }

    /// Total number of compiled rules across all loaded packs.
    pub fn total_rule_count(&self) -> usize {
        self.packs.values().map(CompiledRulePack::rule_count).sum()
    }

    /// Evaluate every candidate against all loaded rule packs matching `media_domain`.
    pub fn analyze(
        &self,
        media_domain: EnumValue<MediaDomain>,
        candidates: &[ReleaseCandidate],
    ) -> Vec<CandidateSignal> {
        let mut signals = Vec::new();
        for candidate in candidates {
            for pack in self.packs.values() {
                if !pack.applies_to_domain(media_domain) {
                    continue;
                }
                for rule in &pack.rules {
                    if !rule.matches(candidate) {
                        continue;
                    }
                    let mut meta: HashMap<String, String> = HashMap::new();
                    meta.insert("pack_id".to_owned(), pack.pack_id.clone());
                    meta.insert("pack_revision".to_owned(), pack.revision.clone());
                    for (k, v) in &rule.metadata {
                        meta.insert(k.clone(), v.clone());
                    }

                    signals.push(CandidateSignal {
                        candidate_id: candidate.candidate_id.clone(),
                        signal_key: rule.signal_key.clone(),
                        tier: rule.tier.clone(),
                        score_delta_hint: rule.score_delta_hint,
                        badges: rule.badges.clone(),
                        metadata: meta.into_iter().collect(),
                        ..Default::default()
                    });
                }
            }
        }
        signals
    }
}

fn insert_unique(
    packs: &mut BTreeMap<String, CompiledRulePack>,
    pack: CompiledRulePack,
) -> Result<(), IntelRulesError> {
    if packs.contains_key(&pack.pack_id) {
        return Err(IntelRulesError::RulePack(format!(
            "duplicate rule pack_id `{}`",
            pack.pack_id
        )));
    }
    packs.insert(pack.pack_id.clone(), pack);
    Ok(())
}

fn collect_pack_files(dir: &Path) -> Result<Vec<PathBuf>, IntelRulesError> {
    let entries = std::fs::read_dir(dir).map_err(|err| {
        IntelRulesError::RulePack(format!(
            "failed to read rule packs directory `{}`: {err}",
            dir.display()
        ))
    })?;

    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| {
            IntelRulesError::RulePack(format!(
                "failed reading directory entry in `{}`: {err}",
                dir.display()
            ))
        })?;
        let path = entry.path();
        if path.is_file() && is_supported_extension(&path) {
            files.push(path);
        }
    }
    Ok(files)
}

fn is_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("yaml")
                || ext.eq_ignore_ascii_case("yml")
                || ext.eq_ignore_ascii_case("json")
        })
}

fn detect_format(path: &Path) -> Result<&'static str, IntelRulesError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    normalize_format(ext)
}

fn normalize_format(raw: &str) -> Result<&'static str, IntelRulesError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "yaml" | "yml" => Ok("yaml"),
        "json" => Ok("json"),
        other => Err(IntelRulesError::RulePack(format!(
            "unsupported rule pack format `{other}` (expected `yaml` or `json`)"
        ))),
    }
}

fn compile_pack(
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

    Ok(CompiledRulePack {
        pack_id,
        name,
        revision,
        domain,
        format: format.to_owned(),
        raw_bytes: raw_bytes.to_vec(),
        rules,
    })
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
