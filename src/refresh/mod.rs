//! Refresh bounded sources off the RPC path. Readers see a complete compiled snapshot.
mod cache;
mod fetch;
mod policy;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use reqwest::Url;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::{IntelRulesConfig, IntelRulesError, RulePackStore};
use cache::Document;

#[derive(Clone, Debug)]
struct Source {
    url: Url,
    path: Option<PathBuf>,
    pin: Option<String>,
    current: Option<Document>,
    retry: Option<Instant>,
}

pub(crate) fn validate(config: &IntelRulesConfig) -> Result<(), IntelRulesError> {
    sources(config).map(|_| ())
}

fn sources(config: &IntelRulesConfig) -> Result<Vec<Source>, IntelRulesError> {
    if !(1..=31_536_000).contains(&config.refresh_interval_secs) {
        return Err(IntelRulesError::Config(
            "refresh interval outside 1..=31536000 seconds".into(),
        ));
    }
    if config.rule_pack_urls.len() > 8 {
        return Err(IntelRulesError::Config(
            "at most eight rule pack URLs are supported".into(),
        ));
    }
    if let Some(dir) = &config.cache_dir
        && (dir.as_os_str().is_empty()
            || (dir.exists() && !dir.is_dir())
            || config.rule_packs_dir.as_ref().is_some_and(|local| {
                local == dir
                    || (local.exists() && local.canonicalize().ok() == dir.canonicalize().ok())
            }))
    {
        return Err(IntelRulesError::Config(
            "use a separate directory for the rule pack cache".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    for raw in &config.rule_pack_urls {
        let (address, pin) = match raw.split_once("#sha256=") {
            None => (raw.as_str(), None),
            Some((url, hash))
                if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                (url, Some(hash.to_ascii_lowercase()))
            }
            _ => {
                return Err(IntelRulesError::Config(
                    "expected a 64-digit SHA-256 pin".into(),
                ));
            }
        };
        let url = policy::parse(address)?;
        if !seen.insert(url.clone()) {
            return Err(IntelRulesError::Config("duplicate rule pack URL".into()));
        }
        let path = config
            .cache_dir
            .as_ref()
            .map(|dir| dir.join(format!("{}.pack", cache::hash(raw.as_bytes()))));
        sources.push(Source {
            url,
            pin,
            path,
            current: None,
            retry: None,
        });
    }
    Ok(sources)
}

#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub store: Arc<RulePackStore>,
    pub stale: bool,
    pub loaded_remote: usize,
}

impl Snapshot {
    fn compile(
        config: &IntelRulesConfig,
        sources: &[Source],
        stale: bool,
    ) -> Result<Self, IntelRulesError> {
        let remote: Vec<_> = sources
            .iter()
            .filter_map(|s| s.current.as_ref().map(|doc| doc.inline(s)))
            .collect();
        let loaded_remote = remote.len();
        let store = RulePackStore::configured(config, remote)?;
        Ok(Self {
            store: Arc::new(store),
            stale: stale || loaded_remote < sources.len(),
            loaded_remote,
        })
    }
}

#[derive(Debug)]
pub(crate) struct Packs {
    state: Arc<RwLock<Snapshot>>,
    worker: OnceLock<JoinHandle<()>>,
    sources: Vec<Source>,
}

impl Packs {
    pub fn load(config: &IntelRulesConfig) -> Result<Self, IntelRulesError> {
        let mut configured = sources(config)?;
        for source in &mut configured {
            source.current = cache::read(source);
        }
        // An unreadable cache never prevents a clean fetch. Local parse errors remain fatal.
        let snapshot = match Snapshot::compile(config, &configured, !configured.is_empty()) {
            Ok(loaded) => loaded,
            Err(_) if configured.iter().any(|s| s.current.is_some()) => {
                for source in &mut configured {
                    source.current = None;
                }
                Snapshot::compile(config, &configured, true)?
            }
            Err(err) => return Err(err),
        };
        let packs = Self {
            state: Arc::new(RwLock::new(snapshot)),
            worker: OnceLock::new(),
            sources: configured,
        };
        packs.start(config);
        Ok(packs)
    }

    pub fn disabled() -> Self {
        Self {
            state: Arc::new(RwLock::new(Snapshot {
                store: Arc::default(),
                stale: true,
                loaded_remote: 0,
            })),
            worker: OnceLock::new(),
            sources: vec![],
        }
    }

    fn start(&self, config: &IntelRulesConfig) {
        if (self.sources.is_empty()
            && config.rule_pack_paths.is_empty()
            && config.rule_packs_dir.is_none())
            || tokio::runtime::Handle::try_current().is_err()
        {
            return;
        }
        self.worker.get_or_init(|| {
            tokio::spawn(run(
                config.clone(),
                self.sources.clone(),
                self.state.clone(),
            ))
        });
    }

    pub fn read(&self, config: &IntelRulesConfig) -> Snapshot {
        self.start(config);
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Packs {
    fn drop(&mut self) {
        if let Some(handle) = self.worker.get() {
            handle.abort();
        }
    }
}

fn compile_update(
    config: &IntelRulesConfig,
    previous: &Snapshot,
    old: &[Source],
    fetched: &[Source],
    stale: bool,
) -> Result<Snapshot, IntelRulesError> {
    let mut next = Snapshot::compile(config, fetched, stale)?;
    if next.store.total_rule_count() == 0 && previous.store.total_rule_count() != 0 {
        return Err(IntelRulesError::RulePack("empty update".into()));
    }
    next.store.check_revisions(&previous.store)?;
    for (before, after) in old.iter().zip(fetched) {
        if let (Some(path), Some(doc)) = (&after.path, &after.current)
            && (before.current != after.current || !path.is_file() || previous.stale)
            && cache::read(after).as_ref() != Some(doc)
            && doc.persist(path).is_err()
        {
            next.stale = true;
            tracing::warn!("could not persist the verified rule pack cache");
        }
    }
    Ok(next)
}

async fn run(config: IntelRulesConfig, mut sources: Vec<Source>, state: Arc<RwLock<Snapshot>>) {
    let interval = Duration::from_secs(config.refresh_interval_secs);
    if sources.is_empty() {
        tokio::time::sleep(interval).await;
    }
    loop {
        let mut fetched = sources.clone();
        let mut stale = false;
        for source in &mut fetched {
            if let Err(reason) = fetch::refresh(source).await {
                stale = true;
                if source.retry.is_none() {
                    source.retry = Some(Instant::now() + Duration::from_secs(30));
                    tracing::warn!(reason, "could not refresh a rule pack");
                }
            }
        }
        let previous = state.read().unwrap_or_else(PoisonError::into_inner).clone();
        let args = (config.clone(), sources.clone(), fetched.clone());
        let result = tokio::task::spawn_blocking(move || {
            compile_update(&args.0, &previous, &args.1, &args.2, stale)
        })
        .await;
        match result {
            Ok(Ok(snapshot)) => {
                *state.write().unwrap_or_else(PoisonError::into_inner) = snapshot;
                sources = fetched;
            }
            _ => {
                for (source, update) in sources.iter_mut().zip(fetched) {
                    source.retry = update.retry;
                }
                state.write().unwrap_or_else(PoisonError::into_inner).stale = true;
                tracing::warn!("rejected rule pack update, keeping previous snapshot");
            }
        }
        tokio::time::sleep(interval).await;
    }
}
