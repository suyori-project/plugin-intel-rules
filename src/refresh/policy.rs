//! Restrict outbound requests to public HTTPS endpoints. Pin every checked
//! address in the HTTP client to avoid resolving an untrusted name twice.

use std::net::{IpAddr, SocketAddr};

use reqwest::{Client, Url, redirect::Policy};

use crate::IntelRulesError;

pub(super) fn parse(raw: &str) -> Result<Url, IntelRulesError> {
    let invalid = || {
        IntelRulesError::Config(
            "expected a public HTTPS rule pack URL without credentials, query or fragment".into(),
        )
    };
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if raw
        .split_once("://")
        .and_then(|(_, tail)| tail.split('/').next())
        .is_some_and(|a| a.contains('@'))
        || url.scheme() != "https"
        || !raw.starts_with("https://")
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.len() > 2048
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(invalid());
    }
    let host = url.domain().ok_or_else(invalid)?;
    if !host.contains('.')
        || host.ends_with('.')
        || host.split('.').any(str::is_empty)
        || [
            ".localhost",
            ".local",
            ".internal",
            ".home.arpa",
            ".lan",
            ".onion",
        ]
        .iter()
        .any(|suffix| host.ends_with(suffix))
    {
        return Err(invalid());
    }
    Ok(url)
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(addr) => !matches!(
            addr.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [168, 63, 129, 16]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0..=2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(addr) => {
            let [a, b, ..] = addr.segments();
            matches!(a, 0x2000..=0x3fff)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

// Use a client-local provider so in-process hosts do not need a global TLS initializer.
pub(super) fn builder() -> Result<reqwest::ClientBuilder, &'static str> {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let tls = rustls::ClientConfig::builder_with_provider(provider.into())
        .with_safe_default_protocol_versions()
        .map_err(|_| "failed to initialize TLS versions")?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Client::builder()
        .use_preconfigured_tls(tls)
        .redirect(Policy::none())
        .no_proxy())
}

pub(super) async fn client(url: &Url) -> Result<Client, &'static str> {
    let host = url.domain().ok_or("missing HTTPS hostname")?;
    let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| "DNS resolution failed")?
        .collect();
    if resolved.is_empty() || !resolved.iter().all(|a| is_public(a.ip())) {
        return Err("rule pack host must resolve exclusively to public addresses");
    }

    builder()?
        .https_only(true)
        .resolve_to_addrs(host, &resolved)
        .user_agent(concat!(
            "suyori-plugin-intel-rules/",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .map_err(|_| "failed to initialize HTTPS client")
}
