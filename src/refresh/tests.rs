use super::fetch::{Change, download};
use super::*;
use std::error::Error;
use std::fs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type AnyError = Box<dyn Error>;
const PACK: &str = include_str!("../../packs/anime-quality.yaml");

fn configured(raw: &str) -> IntelRulesConfig {
    IntelRulesConfig {
        rule_pack_urls: vec![raw.into()],
        ..Default::default()
    }
}

#[test]
fn source_validation_limits_egress_and_checksums() -> Result<(), AnyError> {
    for address in [
        "https://localhost/list",
        "https://example.internal/a.yaml",
        "http://packs.example.org/a",
        "https://127.0.0.1",
        "https://[::1]",
        "https://assets.example.org:8443/a",
        "https://user@assets.example.org/list",
        "https://assets.example.org/p?q=1",
        "https://assets.example.org/p#sha256=00",
        "https://@assets.example.org/a",
        "https://assets.example.org/a#ignored",
        "file:///test",
        "https://host.local/",
    ] {
        assert!(validate(&configured(address)).is_err(), "{address}");
    }
    for bad in ["", "*", "not-quoted", "\"bad\n\"", "W/abc"] {
        assert!(!fetch::valid_tag(bad));
    }
    assert!(fetch::valid_tag("W/\"v1\""));
    let raw = "https://assets.example.org/a.yaml";
    let mut config = configured(raw);
    validate(&config)?;
    config
        .rule_pack_urls
        .push(format!("{raw}#sha256={}", cache::hash(PACK.as_bytes())));
    assert!(validate(&config).is_err());
    config.rule_pack_urls.clear();
    config.refresh_interval_secs = 0;
    assert!(validate(&config).is_err());
    Ok(())
}

#[test]
fn verified_cache_survives_restart_and_rejects_corruption() -> Result<(), AnyError> {
    let tmp = tempfile::tempdir()?;
    let pin = cache::hash(PACK.as_bytes());
    let mut config = configured(&format!(
        "https://assets.example.org/pack.yaml#sha256={pin}"
    ));
    config.cache_dir = Some(tmp.path().into());
    let original = sources(&config)?;
    let mut fetched = original.clone();
    fetched[0].current = Some(Document::new(
        PACK.as_bytes().to_vec(),
        Some("\"a\"".into()),
        Some(&pin),
    )?);
    let before = Snapshot::compile(&config, &original, true)?;
    let after = compile_update(&config, &before, &original, &fetched, false)?;
    assert_eq!(after.store.pack_count(), 1);
    assert!(!after.stale);
    let restored = Packs::load(&config)?.read(&config);
    assert!(restored.stale);
    assert_eq!(restored.loaded_remote, 1);
    let pack = restored
        .store
        .get("anime-quality")
        .ok_or("missing restored pack")?;
    assert_eq!(pack.raw_bytes(), PACK.as_bytes());
    let path = fetched[0].path.as_ref().ok_or("missing cache filename")?;
    let damaged = fs::read_to_string(path)?.replace("Anime quality", "Altered title");
    fs::write(path, damaged)?;
    assert!(cache::read(&fetched[0]).is_none());
    assert_eq!(Packs::load(&config)?.read(&config).store.pack_count(), 0);
    assert!(Document::new(b"different".to_vec(), None, Some(&pin)).is_err());
    Ok(())
}

#[test]
fn malformed_or_reused_revision_cannot_poison_the_last_snapshot() -> Result<(), AnyError> {
    let dir = tempfile::tempdir()?;
    let mut config = configured("https://assets.example.org/a.yaml");
    config.cache_dir = Some(dir.path().to_path_buf());
    let original = sources(&config)?;
    let blank = Snapshot::compile(&config, &original, true)?;
    let mut current = original.clone();
    let doc = format!("revision: alpha\n{PACK}");
    current[0].current = Some(Document::new(
        doc.as_bytes().to_vec(),
        Some("\"ok\"".into()),
        None,
    )?);
    let active = compile_update(&config, &blank, &original, &current, false)?;
    for bad in [
        b"bad: invalid".to_vec(),
        doc.replace("Anime quality", "Changed").into_bytes(),
    ] {
        let mut update = current.clone();
        update[0].current = Some(Document::new(bad, Some("\"bad\"".into()), None)?);
        assert!(compile_update(&config, &active, &current, &update, false).is_err());
        assert_eq!(cache::read(&current[0]), current[0].current);
    }
    let mut update = current.clone();
    update[0].current = Some(Document::new(
        doc.replace("alpha", "beta").into_bytes(),
        Some("\"ok2\"".into()),
        None,
    )?);
    let recovered = compile_update(&config, &active, &current, &update, false)?;
    assert_eq!(recovered.store.list_descriptors()[0].revision, "beta");
    assert_eq!(cache::read(&current[0]), update[0].current);
    Ok(())
}

// Use a real local TCP listener only at the HTTP response parsing boundary.
// Production goes through the dedicated HTTPS client and DNS checks.
async fn exchange(
    response: String,
    etag: Option<&str>,
    pin: Option<&str>,
) -> Result<Change, AnyError> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = Url::parse(&format!("http://{}/pack", listener.local_addr()?))?;
    let server = tokio::spawn(async move {
        let (mut conn, _) = listener.accept().await?;
        let mut data = vec![0; 8192];
        let mut total = 0;
        while !data[..total].ends_with(b"\r\n\r\n") {
            let count = conn.read(&mut data[total..]).await?;
            if count == 0 {
                break;
            }
            total += count;
        }
        conn.write_all(response.as_bytes()).await?;
        Ok::<_, std::io::Error>(String::from_utf8_lossy(&data[..total]).to_ascii_lowercase())
    });
    let result = download(policy::builder()?.build()?, url, etag, pin).await;
    let request = server.await??;
    match etag {
        Some(tag) => assert!(request.contains(&format!("if-none-match: {tag}\r\n"))),
        None => assert!(!request.contains("if-none-match:")),
    }
    Ok(result?)
}

#[tokio::test]
async fn http_revalidation_rate_limits_and_error_recovery() -> Result<(), AnyError> {
    let ok = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"ok\"\r\n\r\n{PACK}",
        PACK.len()
    );
    let pin = cache::hash(PACK.as_bytes());
    let Change::Replace(doc) = exchange(ok.clone(), None, Some(&pin)).await? else {
        return Err("expected a document".into());
    };
    assert_eq!(doc.etag.as_deref(), Some("\"ok\""));
    let same = "HTTP/1.1 304 Not Modified\r\n\r\n".to_owned();
    assert!(matches!(
        exchange(same.clone(), doc.etag.as_deref(), None).await?,
        Change::Same
    ));
    assert!(exchange(same, None, None).await.is_err());
    for status in [429, 503] {
        let reply =
            format!("HTTP/1.1 {status} Retry\r\nRetry-After: 31\r\nContent-Length: 0\r\n\r\n");
        assert!(matches!(exchange(reply, None,None).await?, Change::Retry(d) if d.as_secs()==31));
    }
    for malformed in [
        "HTTP/1.1 200 OK\r\nContent-Length: 524289\r\n\r\n",
        "HTTP/1.1 302 Redirect\r\nLocation: https://example.org\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 500 Error\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\npartial",
    ] {
        assert!(exchange(malformed.into(), None, None).await.is_err());
    }
    assert!(
        exchange(ok.clone(), None, Some(&"0".repeat(64)))
            .await
            .is_err()
    );
    assert!(matches!(
        exchange(ok, doc.etag.as_deref(), Some(&pin)).await?,
        Change::Replace(_)
    ));
    Ok(())
}
