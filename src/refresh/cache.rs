//! Bound, validate and atomically replace last-known-good HTTPS documents.
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::Source;
use crate::{InlineRulePack, engine::MAX_PACK_BYTES};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    pub body: String,
    pub digest: String,
    pub etag: Option<String>,
}

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Document {
    pub fn new(
        body: Vec<u8>,
        etag: Option<String>,
        pin: Option<&str>,
    ) -> Result<Self, &'static str> {
        let digest = hash(&body);
        if pin.is_some_and(|expected| expected != digest) {
            return Err("checksum mismatch");
        }
        let body = String::from_utf8(body).map_err(|_| "invalid rule pack encoding")?;
        Ok(Self { body, digest, etag })
    }

    pub fn inline(&self, source: &Source) -> InlineRulePack {
        InlineRulePack {
            format: if source.url.path().ends_with(".json") {
                "json"
            } else {
                "yaml"
            }
            .into(),
            content: self.body.clone(),
        }
    }

    pub fn persist(&self, path: &Path) -> std::io::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| std::io::Error::other("missing cache directory"))?;
        std::fs::create_dir_all(parent)?;
        let mut file = NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut file, self)?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

pub(super) fn read(source: &Source) -> Option<Document> {
    let path = source.path.as_ref()?;
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take((6 * MAX_PACK_BYTES + 4096) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let doc: Document = serde_json::from_slice(&bytes).ok()?;
    if doc.body.len() > MAX_PACK_BYTES
        || doc.digest != hash(doc.body.as_bytes())
        || source
            .pin
            .as_ref()
            .is_some_and(|expected| expected != &doc.digest)
        || doc
            .etag
            .as_deref()
            .is_some_and(|s| !super::fetch::valid_tag(s))
    {
        return None;
    }
    Some(doc)
}
