//! Random temporary password & manual owner-approval queue (RustDesk-compatible
//! default: accept temporary/fixed password OR explicit owner approval via CLI,
//! desktop UI, or an authorized online device).
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::oneshot,
    time::timeout,
};

const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz";
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Default RustDesk mode: either password (temp or fixed) OR manual approve.
    #[default]
    Both,
    /// Only password (temp or fixed); manual approval disabled.
    Password,
    /// Only manual approval; password ignored.
    Approve,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingInfo {
    pub id: u64,
    pub key: String,
    pub age_secs: u64,
}

struct PendingEntry {
    key: String,
    created: Instant,
    tx: oneshot::Sender<bool>,
}

pub struct ApprovalHub {
    host_id: String,
    temp_password: Mutex<String>,
    pending: Mutex<BTreeMap<u64, PendingEntry>>,
    next_id: AtomicU64,
}

pub fn generate_temp_password() -> String {
    (0..8)
        .map(|_| {
            let idx = (hbb_common::rand::random::<u32>() as usize) % ALPHABET.len();
            ALPHABET[idx] as char
        })
        .collect()
}

pub fn admin_ipc_endpoint(config_path: &Path) -> String {
    let abs = std::fs::canonicalize(config_path).unwrap_or_else(|_| config_path.to_path_buf());
    #[cfg(unix)]
    {
        abs.with_extension("admin.sock")
            .to_string_lossy()
            .into_owned()
    }
    #[cfg(windows)]
    {
        let digest = Sha256::digest(abs.to_string_lossy().as_bytes());
        format!(r"\\.\pipe\neko-admin-{}", hex::encode(&digest[..8]))
    }
}

impl ApprovalHub {
    pub fn new(host_id: String) -> Arc<Self> {
        Arc::new(Self {
            host_id,
            temp_password: Mutex::new(generate_temp_password()),
            pending: Mutex::new(BTreeMap::new()),
            next_id: AtomicU64::new(1),
        })
    }

    pub fn temp_password(&self) -> String {
        self.temp_password.lock().unwrap().clone()
    }

    pub fn refresh_password(&self) -> String {
        let next = generate_temp_password();
        *self.temp_password.lock().unwrap() = next.clone();
        next
    }

    pub fn list(&self) -> Vec<PendingInfo> {
        self.pending
            .lock()
            .unwrap()
            .iter()
            .map(|(id, e)| PendingInfo {
                id: *id,
                key: e.key.clone(),
                age_secs: e.created.elapsed().as_secs(),
            })
            .collect()
    }

    pub fn decide(&self, id: u64, allow: bool) -> bool {
        let entry = self.pending.lock().unwrap().remove(&id);
        if let Some(e) = entry {
            let _ = e.tx.send(allow);
            true
        } else {
            false
        }
    }

    /// Wait for owner approval (up to `APPROVAL_TIMEOUT`). Automatically removes
    /// the pending entry if timed out or cancelled.
    pub async fn request(&self, client_key: String) -> bool {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().unwrap();
            if map.len() >= 16 {
                return false;
            }
            map.insert(
                id,
                PendingEntry {
                    key: client_key.clone(),
                    created: Instant::now(),
                    tx,
                },
            );
        }
        eprintln!("APPROVAL_REQUEST id={id} key={client_key}");
        struct Cleanup<'a>(&'a ApprovalHub, u64);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                self.0.pending.lock().unwrap().remove(&self.1);
            }
        }
        let _guard = Cleanup(self, id);
        matches!(timeout(APPROVAL_TIMEOUT, rx).await, Ok(Ok(true)))
    }
}

#[derive(Deserialize)]
struct AdminCmd {
    cmd: String,
    #[serde(default)]
    id: Option<u64>,
}

async fn handle_admin_conn<S>(stream: S, hub: Arc<ApprovalHub>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (r, mut w) = tokio::io::split(stream);
    let mut line = String::new();
    let mut reader = BufReader::new(r);
    if reader.read_line(&mut line).await.is_err() {
        return;
    }
    let reply = match serde_json::from_str::<AdminCmd>(line.trim()) {
        Ok(c) => match c.cmd.as_str() {
            "status" => serde_json::json!({
                "ok": true,
                "id": hub.host_id,
                "temp_password": hub.temp_password(),
                "pending": hub.list(),
            }),
            "refresh_password" => serde_json::json!({
                "ok": true,
                "temp_password": hub.refresh_password(),
            }),
            "list" => serde_json::json!({
                "ok": true,
                "pending": hub.list(),
            }),
            "approve" => match c.id {
                Some(id) if hub.decide(id, true) => serde_json::json!({"ok": true, "id": id, "decision": "approved"}),
                _ => serde_json::json!({"ok": false, "error": "request not found"}),
            },
            "deny" => match c.id {
                Some(id) if hub.decide(id, false) => serde_json::json!({"ok": true, "id": id, "decision": "denied"}),
                _ => serde_json::json!({"ok": false, "error": "request not found"}),
            },
            _ => serde_json::json!({"ok": false, "error": "unknown command"}),
        },
        Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}),
    };
    let _ = w.write_all(format!("{reply}\n").as_bytes()).await;
    let _ = w.flush().await;
}

/// Serve local user-private admin IPC for `nekotunnel requests` and `auth`.
#[cfg(unix)]
pub async fn serve_admin(endpoint: String, hub: Arc<ApprovalHub>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(&endpoint);
    let listener = tokio::net::UnixListener::bind(&endpoint)?;
    std::fs::set_permissions(&endpoint, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let hub = hub.clone();
        tokio::spawn(handle_admin_conn(stream, hub));
    }
}

#[cfg(windows)]
pub async fn serve_admin(endpoint: String, hub: Arc<ApprovalHub>) -> Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&endpoint)?;
    loop {
        server.connect().await?;
        let connected = server;
        server = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&endpoint)?;
        let hub = hub.clone();
        tokio::spawn(handle_admin_conn(connected, hub));
    }
}

async fn exchange_admin<S>(mut stream: S, payload: serde_json::Value) -> Result<serde_json::Value>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    stream
        .write_all(format!("{payload}\n").as_bytes())
        .await?;
    stream.flush().await?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let val: serde_json::Value = serde_json::from_str(line.trim())?;
    ensure!(
        val.get("ok").and_then(|v| v.as_bool()) == Some(true),
        "{}",
        val.get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("admin command failed")
    );
    Ok(val)
}

pub async fn send_admin(config_path: &Path, payload: serde_json::Value) -> Result<serde_json::Value> {
    let ep = admin_ipc_endpoint(config_path);
    #[cfg(unix)]
    let stream = tokio::net::UnixStream::connect(&ep)
        .await
        .with_context(|| format!("host admin IPC unavailable at {ep} (is `nekotunnel serve` running?)"))?;
    #[cfg(windows)]
    let stream = tokio::net::windows::named_pipe::ClientOptions::new()
        .open(&ep)
        .with_context(|| format!("host admin IPC unavailable at {ep} (is `nekotunnel serve` running?)"))?;
    exchange_admin(stream, payload).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn temp_password_and_approval_round_trip() {
        let hub = ApprovalHub::new("123456789".into());
        let p1 = hub.temp_password();
        assert_eq!(p1.len(), 8);
        let p2 = hub.refresh_password();
        assert_eq!(p2.len(), 8);

        let h2 = hub.clone();
        let req = tokio::spawn(async move { h2.request("client-pub-1".into()).await });
        tokio::time::sleep(Duration::from_millis(30)).await;
        let list = hub.list();
        assert_eq!(list.len(), 1);
        assert!(hub.decide(list[0].id, true));
        assert!(req.await.unwrap());
        assert!(hub.list().is_empty());
    }
}
