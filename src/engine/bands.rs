//! Inclusive, integer-only bands. Missing measurements never match a range.
use serde::Deserialize;
use suyori_contracts::suyori::plugin::v1::ReleaseCandidate;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Band {
    min: Option<u64>,
    max: Option<u64>,
}

impl Band {
    fn valid(&self, limit: u64) -> bool {
        let min = self.min.unwrap_or(1);
        let max = self.max.unwrap_or(limit);
        (self.min.is_some() || self.max.is_some()) && min > 0 && min <= max && max <= limit
    }

    fn contains(&self, value: Option<u64>) -> bool {
        value.is_some_and(|n| n >= self.min.unwrap_or(1) && n <= self.max.unwrap_or(u64::MAX))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bands {
    per_episode_size_bytes: Option<Band>,
    bitrate_kbps: Option<Band>,
}

impl Bands {
    pub(super) fn valid(&self) -> bool {
        (self.per_episode_size_bytes.is_some() || self.bitrate_kbps.is_some())
            && self
                .per_episode_size_bytes
                .as_ref()
                .is_none_or(|b| b.valid(u64::MAX))
            && self
                .bitrate_kbps
                .as_ref()
                .is_none_or(|b| b.valid(u32::MAX.into()))
    }

    pub(super) fn matches(&self, candidate: &ReleaseCandidate) -> bool {
        self.per_episode_size_bytes
            .as_ref()
            .is_none_or(|b| b.contains(candidate.per_episode_size_bytes))
            && self
                .bitrate_kbps
                .as_ref()
                .is_none_or(|b| b.contains(candidate.bitrate_kbps.map(u64::from)))
    }
}
