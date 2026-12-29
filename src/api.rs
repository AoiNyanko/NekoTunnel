//! Minimal RustDesk API client for `/api/sysinfo` and `/api/heartbeat` so
//! headless NekoTunnel hosts appear online in standard RustDesk servers/APIs.
use crate::identity::Config;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{interval, timeout, Duration, Instant},
};
use uuid::Uuid;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
const SYSINFO_RETRY: Duration = Duration::from_secs(60);
const VERSION: &str = "1.5.0";
const VERSION_NUM: i64 = 1005000;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Endpoint {
    https: bool,
    host: String,
    port: u16,
    prefix: String,
}
impl Endpoint {
    fn authority(&self, with_port: bool) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if with_port {
            format!("{host}:{}", self.port)
        } else {
            host
        }
    }
}

fn resolve_endpoint(c: &Config) -> Option<Endpoint> {
    if let Some(raw) = &c.api_server {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        return parse_url(trimmed)
            .ok()
            .filter(|ep| c.protocol != "wss" || ep.https);
    }
    if c.protocol == "wss" {
        return None;
    }
    // Derive `http://<host>:<port - 2>` like standard RustDesk `get_api_server`,
    // skipping loopback addresses so local unit/loopback tests stay self-contained.
    let (host, port) = split_host_port(&c.server)?;
    if matches!(host, "127.0.0.1" | "localhost" | "::1") || port <= 2 {
        return None;
    }
    Some(Endpoint {
        https: false,
        host: host.to_owned(),
        port: port - 2,
        prefix: String::new(),
    })
}

fn split_host_port(addr: &str) -> Option<(&str, u16)> {
    let trimmed = addr.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, port_part) = rest.split_once("]:")?;
        return Some((host, port_part.parse().ok()?));
    }
    let (host, port_part) = trimmed.rsplit_once(':')?;
    if host.is_empty() || host.contains(':') {
        return None;
    }
    Some((host, port_part.parse().ok()?))
}

fn parse_url(url: &str) -> Result<Endpoint> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        bail!("api_server must start with http:// or https://")
    };
    let (authority, prefix) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/').to_owned()),
        None => (rest, String::new()),
    };
    ensure!(!authority.is_empty(), "empty api_server host");
    let (host, port) = if let Some((h, p)) = split_host_port(authority) {
        (h.to_owned(), p)
    } else {
        let h = authority
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(authority);
        ensure!(!h.is_empty(), "empty api_server host");
        (h.to_owned(), if https { 443 } else { 80 })
    };
    Ok(Endpoint {
        https,
        host,
        port,
        prefix,
    })
}

pub(crate) fn hostname() -> String {
    #[cfg(unix)]
    if let Ok(s) = std::fs::read_to_string("/etc/hostname") {
        let s = s.trim();
        if !s.is_empty() {
            return s.to_owned();
        }
    }
    for key in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if !v.is_empty() {
                return v.to_owned();
            }
        }
    }
    "NekoTunnel".to_owned()
}

pub(crate) fn username() -> String {
    for key in ["USER", "USERNAME"] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if !v.is_empty() {
                return v.to_owned();
            }
        }
    }
    "nekotunnel".to_owned()
}

fn memory_gb() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb_str) = rest.split_whitespace().next() {
                    if let Ok(kb) = kb_str.parse::<f64>() {
                        let gb = (kb / 1024.0 / 1024.0 * 100.0).round() / 100.0;
                        return format!("{gb}GB");
                    }
                }
            }
        }
    }
    "0GB".to_owned()
}

fn os_label() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(text) = std::fs::read_to_string("/etc/os-release") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
                let name = rest.trim().trim_matches('"');
                if !name.is_empty() {
                    return format!("linux / {name}");
                }
            }
        }
    }
    format!("{} / NekoTunnel", std::env::consts::OS)
}

fn sysinfo_payload(c: &Config, uuid_b64: &str) -> String {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    json!({
        "id": c.id,
        "uuid": uuid_b64,
        "hostname": hostname(),
        "username": username(),
        "os": os_label(),
        "cpu": format!("{cores}/{cores} cores"),
        "memory": memory_gb(),
        "version": VERSION,
    })
    .to_string()
}

pub(crate) fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .context("tls protocol versions")?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(cfg))
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    ep: &Endpoint,
    path: &str,
    body: &str,
) -> Result<(u16, String)> {
    let host_header = ep.authority(ep.port != if ep.https { 443 } else { 80 });
    let req = format!(
        "POST {}{} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nUser-Agent: NekoTunnel/{}\r\n\r\n{}",
        ep.prefix,
        path,
        host_header,
        body.len(),
        VERSION,
        body
    );
    stream.write_all(req.as_bytes()).await?;
    stream.flush().await?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.len() > 256 * 1024 {
            bail!("api response too large");
        }
    }
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("malformed http response")?;
    let header_str = std::str::from_utf8(&raw[..sep]).context("invalid http header")?;
    let status_line = header_str.lines().next().context("missing status line")?;
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .context("missing status code")?
        .parse()
        .context("bad status code")?;
    let chunked = header_str.lines().any(|l| {
        let low = l.to_ascii_lowercase();
        low.starts_with("transfer-encoding:") && low.contains("chunked")
    });
    let payload = &raw[sep + 4..];
    let text = if chunked {
        decode_chunked(payload)?
    } else {
        String::from_utf8_lossy(payload).into_owned()
    };
    Ok((code, text))
}

fn decode_chunked(mut data: &[u8]) -> Result<String> {
    let mut out = Vec::new();
    loop {
        let pos = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .context("bad chunk header")?;
        let size_str = std::str::from_utf8(&data[..pos])?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16).context("bad chunk size")?;
        data = &data[pos + 2..];
        if size == 0 {
            break;
        }
        ensure!(data.len() >= size + 2, "truncated chunk");
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

async fn post_json(ep: &Endpoint, pref: &str, path: &str, body: &str) -> Result<(u16, String)> {
    timeout(REQUEST_TIMEOUT, async {
        let addr = ep.authority(true);
        let tcp = crate::transport::first_tcp(&addr, pref)
            .await
            .with_context(|| format!("connect api {addr}"))?;
        if ep.https {
            let connector = tokio_rustls::TlsConnector::from(tls_config()?);
            let server_name = rustls::pki_types::ServerName::try_from(ep.host.clone())
                .map_err(|_| anyhow!("invalid tls host {}", ep.host))?;
            let tls = connector.connect(server_name, tcp).await?;
            exchange(tls, ep, path, body).await
        } else {
            exchange(tcp, ep, path, body).await
        }
    })
    .await
    .context("api request timeout")?
}

/// Continuously report `/api/sysinfo` and `/api/heartbeat` to the RustDesk API
/// server. Errors are logged without interrupting the `hbbs` rendezvous loop.
pub async fn run(c: Arc<Config>) {
    let Some(ep) = resolve_endpoint(&c) else {
        return;
    };
    let Ok(uuid) = Uuid::parse_str(&c.uuid) else {
        return;
    };
    let uuid_b64 = B64.encode(uuid.as_bytes());
    let mut sysinfo_uploaded = false;
    let mut last_sysinfo_try: Option<Instant> = None;
    let mut last_err_log: Option<Instant> = None;
    let mut tick = interval(HEARTBEAT_INTERVAL);

    loop {
        tick.tick().await;
        if !sysinfo_uploaded
            && last_sysinfo_try
                .map(|t| t.elapsed() >= SYSINFO_RETRY)
                .unwrap_or(true)
        {
            let body = sysinfo_payload(&c, &uuid_b64);
            match post_json(&ep, &c.ip_family, "/api/sysinfo", &body).await {
                Ok((200..=299, resp)) => {
                    if resp.trim() == "SYSINFO_UPDATED" || !resp.contains("ID_NOT_FOUND") {
                        sysinfo_uploaded = true;
                        eprintln!("api: sysinfo registered ({}:{})", ep.host, ep.port);
                    } else {
                        last_sysinfo_try = None;
                    }
                }
                Ok((code, _)) => {
                    last_sysinfo_try = Some(Instant::now());
                    if last_err_log
                        .map(|t| t.elapsed().as_secs() >= 300)
                        .unwrap_or(true)
                    {
                        eprintln!("api: sysinfo HTTP {code}");
                        last_err_log = Some(Instant::now());
                    }
                }
                Err(e) => {
                    last_sysinfo_try = Some(Instant::now());
                    if last_err_log
                        .map(|t| t.elapsed().as_secs() >= 300)
                        .unwrap_or(true)
                    {
                        eprintln!("api: sysinfo failed: {e}");
                        last_err_log = Some(Instant::now());
                    }
                }
            }
        }

        let hb = json!({
            "id": c.id,
            "uuid": uuid_b64,
            "ver": VERSION_NUM,
            "modified_at": 0,
        })
        .to_string();
        match post_json(&ep, &c.ip_family, "/api/heartbeat", &hb).await {
            Ok((200..=299, resp)) => {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&resp) {
                    if map.contains_key("sysinfo") {
                        sysinfo_uploaded = false;
                        last_sysinfo_try = None;
                    }
                }
            }
            Ok((code, _)) => {
                if last_err_log
                    .map(|t| t.elapsed().as_secs() >= 300)
                    .unwrap_or(true)
                {
                    eprintln!("api: heartbeat HTTP {code}");
                    last_err_log = Some(Instant::now());
                }
            }
            Err(e) => {
                if last_err_log
                    .map(|t| t.elapsed().as_secs() >= 300)
                    .unwrap_or(true)
                {
                    eprintln!("api: heartbeat failed: {e}");
                    last_err_log = Some(Instant::now());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls_and_default_derivation() {
        assert_eq!(
            parse_url("https://help.hanahime.online").unwrap(),
            Endpoint {
                https: true,
                host: "help.hanahime.online".into(),
                port: 443,
                prefix: "".into(),
            }
        );
        assert_eq!(
            parse_url("http://example.com:21114/sub/").unwrap(),
            Endpoint {
                https: false,
                host: "example.com".into(),
                port: 21114,
                prefix: "/sub".into(),
            }
        );
        assert_eq!(
            split_host_port("help.hanahime.online:21116"),
            Some(("help.hanahime.online", 21116))
        );
        assert_eq!(
            split_host_port("127.0.0.1:21116"),
            Some(("127.0.0.1", 21116))
        );
    }
}
