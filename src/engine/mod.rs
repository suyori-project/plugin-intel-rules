//! Declarative YAML/JSON rule-pack store and candidate evaluator.

mod compiler;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use suyori_contracts::buffa::EnumValue;
use suyori_contracts::suyori::common::v1::MediaDomain;
use suyori_contracts::suyori::plugin::v1::{CandidateSignal, ReleaseCandidate, RulePackDescriptor};

use crate::IntelRulesError;
use crate::config::InlineRulePack;
use crate::engine::compiler::{CompiledRule, compile_pack, normalize_format};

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
    pub(crate) fn new(
        pack_id: String,
        name: String,
        revision: String,
        domain: MediaDomain,
        format: String,
        raw_bytes: Vec<u8>,
        rules: Vec<CompiledRule>,
    ) -> Self {
        Self {
            pack_id,
            name,
            revision,
            domain,
            format,
            raw_bytes,
            rules,
        }
    }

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
        Self::load_with_paths(dir, &[], inline_packs)
    }

    /// Load and compile rule packs from an optional directory, explicit pack file paths, and
    /// optional inline packs.
    pub fn load_with_paths(
        dir: Option<&Path>,
        pack_paths: &[PathBuf],
        inline_packs: &[InlineRulePack],
    ) -> Result<Self, IntelRulesError> {
        let mut packs: BTreeMap<String, CompiledRulePack> = BTreeMap::new();

        if let Some(dir_path) = dir {
            let mut files = collect_pack_files(dir_path)?;
            files.sort();
            for file in files {
                let compiled = load_pack_file(&file)?;
                insert_unique(&mut packs, compiled)?;
            }
        }

        for file in pack_paths {
            let compiled = load_pack_file(file)?;
            insert_unique(&mut packs, compiled)?;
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

fn load_pack_file(file: &Path) -> Result<CompiledRulePack, IntelRulesError> {
    if !file.exists() {
        return Err(IntelRulesError::RulePack(format!(
            "rule pack file `{}` does not exist",
            file.display()
        )));
    }
    if !file.is_file() {
        return Err(IntelRulesError::RulePack(format!(
            "rule pack path `{}` is not a regular file",
            file.display()
        )));
    }
    let format = detect_format(file)?;
    let raw_bytes = std::fs::read(file).map_err(|err| {
        IntelRulesError::RulePack(format!(
            "failed to read rule pack `{}`: {err}",
            file.display()
        ))
    })?;
    compile_pack(&raw_bytes, format, &file.display().to_string())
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
    if !dir.exists() {
        return Err(IntelRulesError::RulePack(format!(
            "rule packs directory `{}` does not exist",
            dir.display()
        )));
    }
    if !dir.is_dir() {
        return Err(IntelRulesError::RulePack(format!(
            "rule packs path `{}` is not a directory",
            dir.display()
        )));
    }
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
