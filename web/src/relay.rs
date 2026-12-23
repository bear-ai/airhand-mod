// Additional relays are per WebSocket. Never mutate the primary or its trust store.
use crate::http::App;
use airhand_link::LinkConfig;
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{net::IpAddr, sync::Arc, time::Duration};

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_documentation()
                || matches!(
                    v.octets(),
                    [0 | 224..=255, ..]
                        | [100, 64..=127, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18..=19, ..]
                ))
        }
        IpAddr::V6(v) => {
            matches!(v.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    v.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, ..]
                )
        }
    }
}

fn parse(query: &str) -> Option<(String, String)> {
    let (encoded, fp) = query.strip_prefix("relay=")?.split_once('.')?;
    if encoded.len() > 360 || fp.len() != 64 || !fp.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let server = String::from_utf8(URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    let (host, port) = server.rsplit_once(':')?;
    if host.is_empty()
        || port.parse::<u16>().ok()? == 0
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c))
    {
        return None;
    }
    Some((server, fp.into()))
}

pub async fn resolve(app: &App, query: &str) -> Result<Arc<LinkConfig>, StatusCode> {
    let (server, fp) = parse(query).ok_or(StatusCode::BAD_REQUEST)?;
    // An operator can explicitly approve a private endpoint or a passwordless deployment.
    let approved = crate::env("AIRHAND_WEB_RELAYS").is_some_and(|list| {
        list.split(',')
            .any(|entry| entry.trim().eq_ignore_ascii_case(&format!("{server}={fp}")))
    });
    if !approved && app.auth.is_none() && app.accounts.is_none() {
        return Err(StatusCode::FORBIDDEN);
    }
    // Pass a checked numeric endpoint to QUIC; never resolve the hostname a second time.
    let mut addresses =
        tokio::time::timeout(Duration::from_secs(4), tokio::net::lookup_host(&server))
            .await
            .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let addr = addresses
        .find(|a| approved || public(a.ip()))
        .ok_or(StatusCode::FORBIDDEN)?;
    let link = LinkConfig::new(addr.to_string(), &fp, &app.link.name, &app.link.os)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(Arc::new(link))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        for s in [
            "127.0.0.1",
            "10.1.2.3",
            "169.254.169.254",
            "100.64.1.1",
            "::ffff:127.0.0.1",
            "::1",
            "fd00::1",
            "2002:7f00:1::",
        ] {
            assert!(!public(s.parse().unwrap()));
        }
        assert!(public("8.8.8.8".parse().unwrap()));
    }
    #[test]
    fn pinned_only() {
        let q = format!(
            "relay={}.{}",
            URL_SAFE_NO_PAD.encode("example.org:4433"),
            "ab".repeat(32)
        );
        assert_eq!(parse(&q).unwrap().0, "example.org:4433");
        assert!(parse(&q[..q.len() - 1]).is_none());
        assert!(parse("relay=xxx").is_none());
    }
}
