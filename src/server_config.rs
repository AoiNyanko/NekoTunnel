//! Interoperable with RustDesk Flutter ServerConfig and its config= QR payload.
use crate::identity::Config;
use anyhow::{ensure, Context, Result};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use serde::{Deserialize, Serialize};
use std::net::Ipv6Addr;

#[derive(Serialize, Deserialize)]
struct Server {
    host: String,
    #[serde(default)]
    relay: String,
    #[serde(default)]
    api: String,
    key: String,
}
fn endpoint(input: &str, default: u16) -> Result<String> {
    let input = input.trim();
    if let Ok(ip) = input.parse::<Ipv6Addr>() {
        return Ok(format!("[{ip}]:{default}"));
    }
    if let Some(rest) = input.strip_prefix('[') {
        let (ip, suffix) = rest.split_once(']').context("invalid IPv6 host")?;
        let ip = ip.parse::<Ipv6Addr>()?;
        let port = if suffix.is_empty() {
            default
        } else {
            suffix.strip_prefix(':').context("invalid port")?.parse()?
        };
        ensure!(port > 0, "invalid port");
        return Ok(format!("[{ip}]:{port}"));
    }
    let (host, port) = match input.split_once(':') {
        Some((h, p)) => (h, p.parse::<u16>()?),
        None => (input, default),
    };
    ensure!(
        port > 0
            && !host.is_empty()
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)),
        "invalid server"
    );
    Ok(format!("{host}:{port}"))
}
impl Server {
    fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let raw = text.strip_prefix("config=").unwrap_or(text).trim();
        let mut s: Self = if raw.starts_with('{') {
            serde_json::from_str(raw)?
        } else {
            let encoded = raw
                .chars()
                .rev()
                .collect::<String>()
                .replace('+', "-")
                .replace('/', "_");
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded.trim_end_matches('='))?)?
        };
        s.host = endpoint(&s.host, 21116)?;
        s.relay = if s.relay.trim().is_empty() {
            let (host, p) = s.host.rsplit_once(':').context("missing port")?;
            format!(
                "{}:{}",
                host,
                p.parse::<u16>()?
                    .checked_add(1)
                    .context("invalid inferred relay port")?
            )
        } else {
            endpoint(&s.relay, 21117)?
        };
        s.api = s.api.trim().to_string();
        if !s.api.is_empty() {
            ensure!(
                s.api.is_ascii()
                    && (s.api.starts_with("https://") || s.api.starts_with("http://"))
                    && !s.api.contains(['@', '?', '#', '\\'])
                    && !s
                        .api
                        .bytes()
                        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
                    && !s
                        .api
                        .split("://")
                        .nth(1)
                        .unwrap_or_default()
                        .split('/')
                        .next()
                        .unwrap_or_default()
                        .is_empty(),
                "invalid public API URL"
            )
        }
        s.key = s.key.trim().to_string();
        ensure!(
            STANDARD.decode(&s.key)?.len() == 32,
            "invalid hbbs public key"
        );
        Ok(s)
    }
}
impl Config {
    pub fn create_from_server(path: &std::path::Path, text: &str, host: bool) -> Result<()> {
        let s = Server::parse(text)?;
        crate::identity::create(path, s.host, s.relay, Some(s.api), s.key, host)
    }
    pub fn export_server(&self) -> Result<String> {
        let s = Server {
            host: self.server.clone(),
            relay: self.relay.clone(),
            api: self.api_server.clone().unwrap_or_default(),
            key: self.key.clone(),
        };
        let bytes = serde_json::to_vec(&s)?;
        Server::parse(std::str::from_utf8(&bytes)?)?;
        Ok(URL_SAFE.encode(bytes).chars().rev().collect())
    }
    pub fn import_server(&mut self, text: &str) -> Result<()> {
        let s = Server::parse(text)?;
        self.server = s.host;
        self.relay = s.relay;
        self.api_server = Some(s.api);
        self.key = s.key;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rustdesk_formats() {
        let key = STANDARD.encode([5u8; 32]);
        let raw = format!(r#"{{"host":"[2001:db8::5]:24116","api":"","key":"{key}"}}"#);
        let qr = format!(
            "config={}",
            URL_SAFE.encode(&raw).chars().rev().collect::<String>()
        );
        for data in [raw.clone(), qr] {
            let s = Server::parse(&data).unwrap();
            assert_eq!(s.relay, "[2001:db8::5]:24117");
            assert_eq!(s.key, key);
        }
        assert!(Server::parse(&raw.replace(&key, "")).is_err());
        assert!(endpoint("host:65536", 21116).is_err());
    }
}
