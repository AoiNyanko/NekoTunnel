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
    #[serde(flatten)]
    relay_options: crate::relay::Options,
    #[serde(default)]
    api: String,
    key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ip_family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    protocol: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    wss: String,
}
pub(crate) fn validate_network(family: &str, protocol: &str, gateway: &str) -> Result<()> {
    ensure!(
        matches!(family, "" | "auto" | "ipv4" | "ipv6"),
        "invalid IP family"
    );
    ensure!(
        matches!(
            protocol,
            "" | "auto" | "quic" | "kcp" | "tcp" | "webrtc" | "wss"
        ),
        "invalid protocol"
    );
    if gateway.is_empty() {
        ensure!(protocol != "wss", "missing WSS gateway");
    } else {
        let url = url::Url::parse(gateway).context("invalid WSS gateway")?;
        ensure!(
            gateway.starts_with("wss://")
                && !gateway.contains(['@', '?', '#', '\\'])
                && !gateway.chars().any(|c| c.is_whitespace() || c.is_control())
                && url.host().is_some()
                && url.port() != Some(0)
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && !gateway[6..].trim_end_matches('/').contains('/'),
            "expected wss://host[:port]"
        );
    }
    Ok(())
}
pub(crate) fn endpoint(input: &str, default: u16) -> Result<String> {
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
        s.wss = s.wss.trim().trim_end_matches('/').to_owned();
        validate_network(&s.ip_family, &s.protocol, &s.wss)?;
        s.host = endpoint(&s.host, 21116)?;
        if s.relay.trim().is_empty() {
            ensure!(
                s.relay_options.relay_mode != "fixed",
                "fixed relay address required"
            );
            s.relay_options.relay_mode = "auto".into();
        }
        s.relay_options.validate()?;
        s.relay = if s.relay_options.relay_mode == "auto" {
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
        crate::identity::create_with_network(
            path,
            s.host,
            s.relay,
            Some(s.api),
            s.key,
            host,
            (s.ip_family, s.protocol, s.wss, s.relay_options),
        )
    }
    pub fn export_server(&self) -> Result<String> {
        let s = Server {
            host: self.server.clone(),
            relay: self.relay.clone(),
            relay_options: self.relay_options.clone(),
            api: self.api_server.clone().unwrap_or_default(),
            key: self.key.clone(),
            ip_family: self.ip_family.clone(),
            protocol: self.protocol.clone(),
            wss: self.wss.clone(),
        };
        let bytes = serde_json::to_vec(&s)?;
        Server::parse(std::str::from_utf8(&bytes)?)?;
        Ok(URL_SAFE.encode(bytes).chars().rev().collect())
    }
    pub fn import_server(&mut self, text: &str) -> Result<()> {
        let s = Server::parse(text)?;
        self.server = s.host;
        self.relay = s.relay;
        self.relay_options = s.relay_options;
        self.api_server = Some(s.api);
        self.key = s.key;
        self.ip_family = s.ip_family;
        self.protocol = s.protocol;
        self.wss = s.wss;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_roundtrip_keeps_affinity_and_gateway() {
        let (mut host, mut client, _) = crate::identity::tests::fixture();
        let json = serde_json::json!({
            "host":"broker.example", "key":host.key,
            "protocol":"wss","ip_family":"ipv6","wss":"wss://[2001:db8::4]:8443/"
        });
        host.import_server(&json.to_string()).unwrap();
        client
            .import_server(&host.export_server().unwrap())
            .unwrap();
        assert_eq!(client.protocol, "wss");
        assert_eq!(client.wss, "wss://[2001:db8::4]:8443");
        assert_eq!(client.ip_family, "ipv6");
        assert_eq!(client.server, "broker.example:21116");
        assert_eq!(client.relay, "broker.example:21117");
        let legacy = serde_json::json!({"host":"broker.example","key":host.key});
        client.import_server(&legacy.to_string()).unwrap();
        assert!(client.protocol.is_empty() && client.wss.is_empty() && client.ip_family.is_empty());
    }
    #[test]
    fn do_not_guess_or_downgrade_gateway() {
        for invalid in [
            "",
            "ws://relay.test",
            "wss://user@relay.test",
            "wss://relay.test/api",
            "wss://relay.test:0",
            "wss://relay.test?p=1",
            "wss://relay.test#id",
        ] {
            assert!(validate_network("auto", "wss", invalid).is_err());
        }
        assert!(validate_network("ipv5", "auto", "").is_err());
        assert!(validate_network("ipv6", "ws", "").is_err());
    }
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
