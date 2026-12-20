//! Conditional fetch over verified, pinned HTTPS. Never include URLs or bodies in diagnostics.
use std::time::{Duration, SystemTime};

use reqwest::{
    Client, StatusCode, Url,
    header::{ETAG, IF_NONE_MATCH, RETRY_AFTER},
};
use tokio::time::{Instant, timeout};

use super::{Source, cache::Document, policy};
use crate::engine::MAX_PACK_BYTES;

pub(super) enum Change {
    Same,
    Replace(Document),
    Retry(Duration),
}

pub(super) fn valid_tag(tag: &str) -> bool {
    let token = tag.strip_prefix("W/").unwrap_or(tag);
    tag.len() <= 512
        && token
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .is_some_and(|s| s.bytes().all(|b| b == b'!' || (35..=126).contains(&b)))
}

pub(super) async fn refresh(source: &mut Source) -> Result<(), &'static str> {
    if source.retry.is_some_and(|until| until > Instant::now()) {
        return Err("backoff active");
    }
    source.retry = None;
    let reply = timeout(Duration::from_secs(12), async {
        let client = policy::client(&source.url).await?;
        let etag = source.current.as_ref().and_then(|doc| doc.etag.as_deref());
        download(client, source.url.clone(), etag, source.pin.as_deref()).await
    })
    .await
    .map_err(|_| "rule pack fetch timed out")??;
    match reply {
        Change::Same => {}
        Change::Replace(doc) => source.current = Some(doc),
        Change::Retry(delay) => {
            source.retry = Some(Instant::now() + delay);
            return Err("upstream requested backoff");
        }
    }
    source.retry = None;
    Ok(())
}

pub(super) async fn download(
    client: Client,
    url: Url,
    etag: Option<&str>,
    pin: Option<&str>,
) -> Result<Change, &'static str> {
    let mut req = client.get(url);
    if let Some(tag) = etag {
        req = req.header(IF_NONE_MATCH, tag);
    }
    let mut resp = req.send().await.map_err(|_| "rule pack fetch failed")?;
    match resp.status() {
        StatusCode::NOT_MODIFIED if etag.is_some() => return Ok(Change::Same),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            let delay = resp
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| {
                    s.parse::<u64>().ok().map(Duration::from_secs).or_else(|| {
                        httpdate::parse_http_date(s)
                            .ok()?
                            .duration_since(SystemTime::now())
                            .ok()
                    })
                })
                .unwrap_or(Duration::from_secs(60));
            return Ok(Change::Retry(
                delay.clamp(Duration::from_secs(1), Duration::from_secs(31_536_000)),
            ));
        }
        StatusCode::OK => {}
        _ => return Err("unexpected HTTP status"),
    }
    let tag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|s| valid_tag(s))
        .map(str::to_owned);
    if resp
        .content_length()
        .is_some_and(|size| size > MAX_PACK_BYTES as u64)
    {
        return Err("rule pack too large");
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "failed to read response")? {
        if chunk.len() > MAX_PACK_BYTES - body.len() {
            return Err("rule pack too large");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Change::Replace(Document::new(body, tag, pin)?))
}
