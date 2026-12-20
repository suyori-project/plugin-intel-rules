//! Embedded defaults and size-bounded operator files.
use super::{CompiledRulePack, MAX_PACK_BYTES, RulePackStore, compile_pack, normalize_format};
use crate::{InlineRulePack, IntelRulesConfig, IntelRulesError};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

pub(super) const MAX_PACKS: usize = 32;
const DEFAULTS: &[(&str, &str)] = &[
    (
        "anime-quality",
        include_str!("../../packs/anime-quality.yaml"),
    ),
    (
        "movies-trash",
        include_str!("../../packs/movies-trash.yaml"),
    ),
    ("shows-trash", include_str!("../../packs/shows-trash.yaml")),
    (
        "tv-safe-compat",
        include_str!("../../packs/tv-safe-compat.yaml"),
    ),
];

const OPTIONAL: &[(&str, &str)] = &[
    (
        "quality_balanced",
        include_str!("../../packs/quality_balanced.yaml"),
    ),
    (
        "anime_preservation",
        include_str!("../../packs/anime_preservation.yaml"),
    ),
    ("tv_safe_hdr", include_str!("../../packs/tv_safe_hdr.yaml")),
];

impl RulePackStore {
    /// Compile all selected sources together. Never silently shadow a pack with the same ID.
    pub(crate) fn configured(
        cfg: &IntelRulesConfig,
        mut remote: Vec<InlineRulePack>,
    ) -> Result<Self, IntelRulesError> {
        let has_custom = cfg.rule_packs_dir.is_some()
            || !cfg.rule_pack_paths.is_empty()
            || !cfg.rule_pack_urls.is_empty()
            || !cfg.inline_packs.is_empty();
        let builtin = match cfg.bundled_packs.as_deref() {
            None if !has_custom => DEFAULTS.to_vec(),
            None => Vec::new(),
            Some(ids) => ids
                .iter()
                .map(|id| {
                    DEFAULTS
                        .iter()
                        .chain(OPTIONAL)
                        .copied()
                        .find(|(key, _)| key == id)
                        .ok_or_else(|| IntelRulesError::Config("unknown bundled rule pack".into()))
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        remote.extend(builtin.into_iter().map(|(_, doc)| InlineRulePack {
            format: "yaml".into(),
            content: doc.to_owned(),
        }));
        remote.extend(cfg.inline_packs.iter().cloned());
        Self::load_with_paths(cfg.rule_packs_dir.as_deref(), &cfg.rule_pack_paths, &remote)
    }

    pub(crate) fn check_revisions(&self, previous: &Self) -> Result<(), IntelRulesError> {
        for (key, pack) in &self.packs {
            if let Some(old) = previous.get(key)
                && old.revision == pack.revision
                && old.raw_bytes != pack.raw_bytes
            {
                return Err(IntelRulesError::RulePack(
                    "changed document reuses a revision".into(),
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn load_pack_file(
    file: &Path,
    budget: &mut super::compiler::CompileBudget,
) -> Result<CompiledRulePack, IntelRulesError> {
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
    let mut raw_bytes = Vec::new();
    std::fs::File::open(file)
        .and_then(|file| {
            file.take(MAX_PACK_BYTES as u64 + 1)
                .read_to_end(&mut raw_bytes)
        })
        .map_err(|err| {
            IntelRulesError::RulePack(format!(
                "failed to read rule pack `{}`: {err}",
                file.display()
            ))
        })?;
    compile_pack(&raw_bytes, format, &file.display().to_string(), budget)
}

pub(super) fn insert_unique(
    packs: &mut BTreeMap<String, CompiledRulePack>,
    pack: CompiledRulePack,
) -> Result<(), IntelRulesError> {
    if packs.len() >= MAX_PACKS {
        return Err(IntelRulesError::RulePack("too many rule packs".into()));
    }
    if packs.contains_key(&pack.pack_id) {
        return Err(IntelRulesError::RulePack(format!(
            "duplicate rule pack_id `{}`",
            pack.pack_id
        )));
    }
    packs.insert(pack.pack_id.clone(), pack);
    Ok(())
}

pub(super) fn collect_pack_files(dir: &Path) -> Result<Vec<PathBuf>, IntelRulesError> {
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
            if files.len() >= MAX_PACKS {
                return Err(IntelRulesError::RulePack(
                    "too many files in rule pack directory".into(),
                ));
            }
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
