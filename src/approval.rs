//! Owner-only local management and session-scoped or explicitly remembered delegated approvals.
use crate::log_locale::Message as L;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
#[cfg(windows)]
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::oneshot,
    time::timeout,
};
use uuid::Uuid;

#[path = "devices.rs"]
mod devices;
const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz";
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
pub const ADMIN_SERVICE: &str = "nekotunnel.admin";
const IPC_TIMEOUT: Duration = Duration::from_secs(5);

pub fn login_timeout(manual: bool) -> Duration {
    if manual {
        APPROVAL_TIMEOUT + Duration::from_secs(5)
    } else {
        Duration::from_secs(15)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    #[default]
    Both,
    Password,
    Approve,
}

#[derive(Clone, Serialize)]
pub struct Controller {
    pub key: String,
    pub client_id: String,
    pub services: Vec<String>,
    #[serde(skip)]
    pub temporary: Option<u64>,
}

struct Pending {
    who: Controller,
    created: Instant,
    tx: oneshot::Sender<bool>,
}
struct Online {
    who: Controller,
    delegated: bool,
    disconnect: oneshot::Sender<()>,
}
struct State {
    devices: devices::Directory,
    password: String,
    generation: u64,
    temporary_uses: usize,
    pending: BTreeMap<u64, Pending>,
    sessions: BTreeMap<Uuid, Online>,
}
impl State {
    fn rotate(&mut self) {
        self.password = generate_temp_password();
        self.generation += 1;
        self.temporary_uses = 0;
    }
}
pub struct ApprovalHub {
    host_id: String,
    mode: AuthMode,
    embedded: bool,
    state: Mutex<State>,
}

/// Owned by the mux loop, never by a stream or the controller's persistent identity.
pub struct SessionGuard {
    pub id: Uuid,
    hub: Arc<ApprovalHub>,
    _lease: Option<TemporaryLease>,
    pub(crate) disconnected: oneshot::Receiver<()>,
}
impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.hub.state.lock().unwrap().sessions.remove(&self.id);
    }
}

/// Legacy and benchmark connections also count towards password rotation,
/// without becoming eligible to manage other connections.
pub struct TemporaryLease {
    hub: Arc<ApprovalHub>,
    generation: u64,
}
impl Drop for TemporaryLease {
    fn drop(&mut self) {
        let mut state = self.hub.state.lock().unwrap();
        if self.generation == state.generation {
            state.temporary_uses -= 1;
            if state.temporary_uses == 0 {
                state.rotate();
            }
        }
    }
}

pub fn generate_temp_password() -> String {
    use hbb_common::rand::Rng;
    let mut rng = hbb_common::rand::thread_rng();
    (0..8)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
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
        Self::with_mode(host_id, AuthMode::Both)
    }
    pub fn with_mode(host_id: String, mode: AuthMode) -> Arc<Self> {
        Self::build(host_id, mode, false)
    }
    fn build(host_id: String, mode: AuthMode, embedded: bool) -> Arc<Self> {
        Arc::new(Self {
            host_id,
            mode,
            embedded,
            state: Mutex::new(State {
                password: generate_temp_password(),
                devices: Default::default(),
                generation: 1,
                temporary_uses: 0,
                pending: BTreeMap::new(),
                sessions: BTreeMap::new(),
            }),
        })
    }
    pub fn for_profile(path: &Path, c: &crate::identity::Config) -> Result<Arc<Self>> {
        Self::for_runtime(path, c, false)
    }
    pub(crate) fn for_runtime(
        path: &Path,
        c: &crate::identity::Config,
        embedded: bool,
    ) -> Result<Arc<Self>> {
        let hub = Self::build(c.id.clone(), c.auth_mode, embedded);
        hub.state.lock().unwrap().devices = devices::Directory::open(path, c)?;
        Ok(hub)
    }
    #[cfg(feature = "node")]
    pub fn forget_offline(path: &Path, c: &crate::identity::Config, id: &str) -> Result<()> {
        // Reserve the same owner endpoint as a running Host while editing.
        let hub = Self::with_mode(c.id.clone(), c.auth_mode);
        let _reservation = admin_listener(admin_ipc_endpoint(path), hub)?;
        devices::Directory::open(path, c)?.forget(id)?;
        Ok(())
    }
    pub fn history(path: &Path, c: &crate::identity::Config) -> Result<Value> {
        Ok(json!(devices::Directory::open(path, c)?
            .rows
            .values()
            .collect::<Vec<_>>()))
    }
    pub fn temporary(&self) -> (String, u64) {
        let state = self.state.lock().unwrap();
        (state.password.clone(), state.generation)
    }
    pub fn lease(self: &Arc<Self>, generation: u64) -> Result<TemporaryLease> {
        let mut state = self.state.lock().unwrap();
        ensure!(
            self.mode != AuthMode::Approve && generation == state.generation,
            "temporary password expired"
        );
        state.temporary_uses += 1;
        Ok(TemporaryLease {
            hub: self.clone(),
            generation,
        })
    }
    pub fn online(self: &Arc<Self>, who: Controller) -> Result<SessionGuard> {
        let lease = who
            .temporary
            .map(|generation| self.lease(generation))
            .transpose()?;
        let mut state = self.state.lock().unwrap();
        let id = Uuid::new_v4();
        let (disconnect, disconnected) = oneshot::channel();
        if !who.client_id.is_empty() && state.devices.record(&who, false).is_err() {
            crate::diagnostics::warning!(L::History, "{}", L::SaveHistory);
        }
        let delegated = state.devices.delegated(&who);
        state.sessions.insert(
            id,
            Online {
                who,
                disconnect,
                delegated,
            },
        );
        Ok(SessionGuard {
            id,
            _lease: lease,
            disconnected,
            hub: self.clone(),
        })
    }
    pub fn delegated(&self, id: Uuid) -> bool {
        self.state
            .lock()
            .unwrap()
            .sessions
            .get(&id)
            .is_some_and(|s| s.delegated)
    }
    pub async fn request(&self, who: Controller) -> bool {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut state = self.state.lock().unwrap();
            if state.devices.trusts(&who) {
                return true;
            }
            if state.pending.len() >= 16 {
                return false;
            }
            // Keep IDs exact for JS/Dart. A command from a previous Host must not
            // accidentally approve the first request after a restart.
            let id = loop {
                let id = hbb_common::rand::random::<u64>() >> 12;
                if id != 0 && !state.pending.contains_key(&id) {
                    break id;
                }
            };
            state.pending.insert(
                id,
                Pending {
                    who,
                    created: Instant::now(),
                    tx,
                },
            );
            id
        };
        if self.embedded {
            crate::diagnostics::debug(L::Login, L::Pending);
        } else {
            eprintln!("APPROVAL_REQUEST id={id}");
        }
        struct Cleanup<'a>(&'a ApprovalHub, u64);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                self.0.state.lock().unwrap().pending.remove(&self.1);
            }
        }
        let _guard = Cleanup(self, id);
        matches!(timeout(APPROVAL_TIMEOUT, rx).await, Ok(Ok(true)))
    }

    // Authorization, expiry, revocation and first-writer-wins are checked under
    // the same lock, including for streams opened before a revocation.
    fn execute(&self, session: Option<Uuid>, cmd: AdminCmd) -> Result<Value> {
        let mut state = self.state.lock().unwrap();
        let delegate = if let Some(sid) = session {
            let online = state
                .sessions
                .get(&sid)
                .filter(|s| s.delegated)
                .context("not delegated")?;
            ensure!(
                matches!(
                    cmd,
                    AdminCmd::List | AdminCmd::Approve { .. } | AdminCmd::Deny { .. }
                ),
                "owner only"
            );
            Some(online.who.clone())
        } else {
            None
        };
        let visible = |p: &Pending| {
            p.created.elapsed() < APPROVAL_TIMEOUT
                && !p.tx.is_closed()
                && delegate.as_ref().is_none_or(|d| {
                    d.key != p.who.key
                        && (d.client_id.is_empty() || d.client_id != p.who.client_id)
                        && p.who.services.iter().all(|name| d.services.contains(name))
                })
        };
        match cmd {
            AdminCmd::Status | AdminCmd::List => {
                let pending: Vec<_> = state
                    .pending
                    .iter()
                    .filter(|(_, p)| visible(p))
                    .map(|(id, p)| {
                        let mut item = json!(p.who);
                        item["id"] = json!(id);
                        item["age_secs"] = json!(p.created.elapsed().as_secs());
                        item
                    })
                    .collect();
                if matches!(cmd, AdminCmd::List) {
                    return Ok(json!({"ok":true,"pending":pending}));
                }
                let sessions: Vec<_> = state
                    .sessions
                    .iter()
                    .map(|(id, s)| {
                        let mut item = json!(s.who);
                        item["session"] = json!(id.to_string());
                        item["delegated"] = json!(s.delegated);
                        item
                    })
                    .collect();
                let mut result = json!({"ok":true,"id":self.host_id,"auth_mode":self.mode,"pending":pending,"sessions":sessions});
                result["devices"] = json!(state.devices.rows.values().collect::<Vec<_>>());
                if self.mode != AuthMode::Approve {
                    result["temp_password"] = json!(state.password);
                }
                Ok(result)
            }
            AdminCmd::RefreshPassword => {
                ensure!(self.mode != AuthMode::Approve, "password login disabled");
                state.rotate();
                Ok(json!({"ok":true,"temp_password":state.password}))
            }
            AdminCmd::DeviceDelegation { device, enable } => {
                let key = state.devices.set_delegate(&device, enable)?;
                let State {
                    devices, sessions, ..
                } = &mut *state;
                for s in sessions.values_mut().filter(|s| s.who.key == key) {
                    s.delegated = devices.delegated(&s.who);
                }
                Ok(json!({"ok":true}))
            }
            AdminCmd::Forget { device } => {
                let key = state.devices.forget(&device)?;
                state.sessions.retain(|_, s| s.who.key != key);
                state.pending.retain(|_, p| p.who.key != key);
                Ok(json!({"ok":true}))
            }
            AdminCmd::Approve { id } | AdminCmd::ApproveRemember { id } | AdminCmd::Deny { id } => {
                let allow = !matches!(cmd, AdminCmd::Deny { .. });
                ensure!(
                    state.pending.get(&id).is_some_and(visible),
                    "request not found"
                );
                if matches!(cmd, AdminCmd::ApproveRemember { .. }) {
                    let who = state.pending[&id].who.clone();
                    state.devices.record(&who, true)?;
                }
                let p = state.pending.remove(&id).context("request not found")?;
                ensure!(p.tx.send(allow).is_ok(), "request expired");
                Ok(json!({"ok":true,"id":id,"decision":if allow{"approved"}else{"denied"}}))
            }
            AdminCmd::Disconnect { session } => {
                let id = Uuid::parse_str(&session)?;
                let online = state.sessions.remove(&id).context("session not found")?;
                // Revocation and removal are atomic. No stream can make a decision
                // while the mux is draining this session's shutdown notification.
                online
                    .disconnect
                    .send(())
                    .map_err(|_| anyhow::anyhow!("session closed"))?;
                Ok(json!({"ok":true,"session":session}))
            }
            AdminCmd::Delegate { ref session } | AdminCmd::Revoke { ref session } => {
                let id = Uuid::parse_str(session)?;
                if matches!(cmd, AdminCmd::Revoke { .. }) {
                    let who = &state.sessions.get(&id).context("session not found")?.who;
                    if state.devices.delegated(who) {
                        let device = state.devices.rows[&who.key].id.clone();
                        let key = state.devices.set_delegate(&device, false)?;
                        for other in state.sessions.values_mut().filter(|s| s.who.key == key) {
                            other.delegated = false;
                        }
                    }
                }
                let s = state.sessions.get_mut(&id).context("session not found")?;
                s.delegated = matches!(cmd, AdminCmd::Delegate { .. });
                Ok(json!({"ok":true,"session":session,"delegated":s.delegated}))
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum AdminCmd {
    Status,
    RefreshPassword,
    List,
    Approve { id: u64 },
    ApproveRemember { id: u64 },
    Forget { device: String },
    DeviceDelegation { device: String, enable: bool },
    Deny { id: u64 },
    Delegate { session: String },
    Revoke { session: String },
    Disconnect { session: String },
}

async fn line<T: AsyncRead + Unpin>(s: T, limit: u64) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    BufReader::new(s.take(limit))
        .read_until(b'\n', &mut b)
        .await?;
    ensure!(b.last() == Some(&b'\n'), "invalid admin frame");
    Ok(b)
}
pub async fn handle_admin_conn<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    hub: Arc<ApprovalHub>,
    session: Option<Uuid>,
) {
    let _ = timeout(IPC_TIMEOUT, async {
        let request = line(&mut stream, 2048).await?;
        let reply = match serde_json::from_slice(&request) {
            Ok(cmd) => hub
                .execute(session, cmd)
                .unwrap_or_else(|e| json!({"ok":false,"error":e.to_string()})),
            Err(_) => json!({"ok":false,"error":"invalid command"}),
        };
        stream.write_all(format!("{reply}\n").as_bytes()).await?;
        stream.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    })
    .await;
}

/// Bind before registration. A second runtime may not replace a live socket.
pub fn admin_listener(
    endpoint: String,
    hub: Arc<ApprovalHub>,
) -> Result<impl std::future::Future<Output = Result<()>>> {
    #[cfg(unix)]
    let (listener, guard) = {
        use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
        if let Ok(meta) = std::fs::symlink_metadata(&endpoint) {
            ensure!(
                meta.file_type().is_socket()
                    && meta.uid() == std::fs::metadata("/proc/self")?.uid(),
                "unsafe admin socket"
            );
            match std::os::unix::net::UnixStream::connect(&endpoint) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(&endpoint)?
                }
                _ => anyhow::bail!("admin socket already in use"),
            }
        }
        let server = tokio::net::UnixListener::bind(&endpoint)?;
        std::fs::set_permissions(&endpoint, std::fs::Permissions::from_mode(0o600))?;
        (server, crate::ipc::Cleanup(endpoint))
    };
    #[cfg(windows)]
    let mut listener = crate::ipc::pipe(&endpoint, true)?;
    Ok(async move {
        #[cfg(unix)]
        let _guard = guard;
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            #[cfg(unix)]
            let accept = async { listener.accept().await.map(|(s, _)| s) };
            #[cfg(windows)]
            let accept = async {
                listener.connect().await?;
                Ok::<_, anyhow::Error>(std::mem::replace(
                    &mut listener,
                    crate::ipc::pipe(&endpoint, false)?,
                ))
            };
            tokio::select! {
                stream=accept,if tasks.len()<32=>{tasks.spawn(handle_admin_conn(stream?,hub.clone(),None));}
                Some(_)=tasks.join_next(),if !tasks.is_empty()=>{}
            }
        }
    })
}

async fn exchange_admin<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    payload: Value,
) -> Result<Value> {
    stream.write_all(format!("{payload}\n").as_bytes()).await?;
    stream.flush().await?;
    let val: Value = serde_json::from_slice(&line(stream, 256 * 1024).await?)?;
    ensure!(
        val.get("ok").and_then(Value::as_bool) == Some(true),
        "{}",
        val.get("error")
            .and_then(Value::as_str)
            .unwrap_or("admin command failed")
    );
    Ok(val)
}
pub async fn send_admin(config_path: &Path, payload: Value) -> Result<Value> {
    let ep = admin_ipc_endpoint(config_path);
    let stream = crate::ipc::dial(&ep).await.with_context(|| {
        format!("host admin IPC unavailable at {ep} (is nekotunnel serve running?)")
    })?;
    timeout(IPC_TIMEOUT, exchange_admin(stream, payload)).await?
}
pub async fn remote_requests(tx: &crate::mux::Dialer, payload: Value) -> Result<Value> {
    let cmd: AdminCmd = serde_json::from_value(payload.clone())?;
    ensure!(
        matches!(
            cmd,
            AdminCmd::List | AdminCmd::Approve { .. } | AdminCmd::Deny { .. }
        ),
        "owner only"
    );
    let stream = crate::mux::open(tx, ADMIN_SERVICE).await?;
    timeout(IPC_TIMEOUT, exchange_admin(stream, payload)).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn client(id: &str, services: &[&str]) -> Controller {
        Controller {
            key: format!("pub-{id}"),
            client_id: id.to_owned(),
            services: services.iter().map(|s| s.to_string()).collect(),
            temporary: None,
        }
    }
    async fn request(
        hub: &Arc<ApprovalHub>,
        who: Controller,
    ) -> (u64, tokio::task::JoinHandle<bool>) {
        let key = who.key.clone();
        let shared = hub.clone();
        let task = tokio::spawn(async move { shared.request(who).await });
        let id = timeout(Duration::from_secs(2), async {
            loop {
                if let Some(id) = hub
                    .state
                    .lock()
                    .unwrap()
                    .pending
                    .iter()
                    .find_map(|(id, p)| (p.who.key == key).then_some(*id))
                {
                    break id;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        (id, task)
    }
    #[tokio::test]
    async fn remembered_approval_is_scoped_persistent_and_revocable() {
        let (mut profile, _, _) = crate::identity::tests::fixture();
        let file = std::env::temp_dir().join(format!("{}.json", Uuid::new_v4()));
        let open = |c: &crate::identity::Config| ApprovalHub::for_profile(&file, c).unwrap();
        let hub = open(&profile);
        let who = client("signed", &["harness"]);
        let (id, wait) = request(&hub, who.clone()).await;
        let delegate = hub.online(client("delegate", &["harness"])).unwrap();
        hub.execute(
            None,
            AdminCmd::Delegate {
                session: delegate.id.to_string(),
            },
        )
        .unwrap();
        assert!(hub
            .execute(Some(delegate.id), AdminCmd::ApproveRemember { id })
            .is_err());
        hub.execute(None, AdminCmd::ApproveRemember { id }).unwrap();
        assert!(wait.await.unwrap());
        drop(delegate);
        drop(hub);
        let hub = open(&profile);
        assert!(hub.request(who.clone()).await);
        for changed in [
            Controller {
                key: "other".into(),
                ..who.clone()
            },
            Controller {
                client_id: "other".into(),
                ..who.clone()
            },
            client("signed", &["harness", "files"]),
        ] {
            let (id, wait) = request(&hub, changed).await;
            hub.execute(None, AdminCmd::Deny { id }).unwrap();
            assert!(!wait.await.unwrap());
        }
        let mut online = hub.online(who.clone()).unwrap();
        let status = hub.execute(None, AdminCmd::Status).unwrap();
        let device = status["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["trusted"] == true)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        profile.id = "999999999".into();
        assert!(open(&profile).state.lock().unwrap().devices.rows.is_empty());
        hub.execute(None, AdminCmd::Forget { device }).unwrap();
        let _ = timeout(Duration::from_secs(1), &mut online.disconnected)
            .await
            .unwrap();
        profile.id = "123456789".into();
        assert!(!open(&profile).state.lock().unwrap().devices.trusts(&who));
        std::fs::remove_file(file.with_extension("devices.json")).unwrap();
    }
    #[tokio::test]
    async fn approval_lifetime_and_single_decision() {
        let hub = ApprovalHub::new("host".into());
        let (id, waiting) = request(&hub, client("a", &["harness"])).await;
        let data = hub.execute(None, AdminCmd::Status).unwrap();
        assert_eq!(data["pending"][0]["client_id"], "a");
        assert_eq!(data["pending"][0]["services"][0], "harness");
        assert_eq!(data["temp_password"].as_str().unwrap().len(), 8);
        hub.execute(None, AdminCmd::Approve { id }).unwrap();
        assert!(hub.execute(None, AdminCmd::Deny { id }).is_err());
        assert!(waiting.await.unwrap());
        let (id, waiting) = request(&hub, client("b", &["harness"])).await;
        waiting.abort();
        let _ = waiting.await;
        assert!(hub.execute(None, AdminCmd::Approve { id }).is_err());
        let (id, waiting) = request(&hub, client("c", &["harness"])).await;
        hub.state
            .lock()
            .unwrap()
            .pending
            .get_mut(&id)
            .unwrap()
            .created -= APPROVAL_TIMEOUT;
        assert!(hub.execute(None, AdminCmd::Approve { id }).is_err());
        waiting.abort();
    }
    #[tokio::test]
    async fn remembered_delegation_is_separate_from_login_and_revocable_offline() {
        let hub = ApprovalHub::new("host".into());
        let who = client("a", &["harness"]);
        let session = hub.online(who.clone()).unwrap();
        let device = hub.state.lock().unwrap().devices.rows[&who.key].id.clone();
        let set = |enable| AdminCmd::DeviceDelegation {
            device: device.clone(),
            enable,
        };
        hub.execute(None, set(true)).unwrap();
        assert!(hub.delegated(session.id));
        assert!(hub.execute(Some(session.id), set(false)).is_err());
        assert!(!hub.state.lock().unwrap().devices.trusts(&who));
        drop(session);
        let next = hub.online(who.clone()).unwrap();
        assert!(hub.delegated(next.id));
        drop(next);
        hub.execute(None, set(false)).unwrap();
        assert!(!hub.delegated(hub.online(who).unwrap().id));
    }

    #[tokio::test]
    async fn delegation_is_scoped_rechecked_and_never_inherited() {
        let hub = ApprovalHub::new("host".into());
        let who = client("a", &["harness"]);
        let session = hub.online(who.clone()).unwrap();
        let sid = Some(session.id);
        let (my_id, own) = request(&hub, who.clone()).await;
        let (wider_id, wider) = request(&hub, client("b", &["harness", "files.v2"])).await;
        let (id, other) = request(&hub, client("c", &["harness"])).await;
        assert!(hub.execute(sid, AdminCmd::List).is_err());
        let grant = || AdminCmd::Delegate {
            session: session.id.to_string(),
        };
        hub.execute(None, grant()).unwrap();
        assert!(hub.execute(sid, grant()).is_err());
        assert!(hub.execute(sid, AdminCmd::Status).is_err());
        assert!(hub
            .execute(
                sid,
                AdminCmd::Disconnect {
                    session: session.id.to_string()
                }
            )
            .is_err());
        assert!(hub.execute(sid, AdminCmd::RefreshPassword).is_err());
        assert!(hub.execute(sid, AdminCmd::Approve { id: my_id }).is_err());
        assert!(hub.execute(sid, AdminCmd::Deny { id: wider_id }).is_err());
        let list = hub.execute(sid, AdminCmd::List).unwrap();
        assert!(list.get("temp_password").is_none());
        assert_eq!(list["pending"].as_array().unwrap().len(), 1);
        assert_eq!(list["pending"][0]["id"], id);
        hub.execute(
            None,
            AdminCmd::Revoke {
                session: session.id.to_string(),
            },
        )
        .unwrap();
        assert!(hub.execute(sid, AdminCmd::Approve { id }).is_err());
        hub.execute(None, grant()).unwrap();
        hub.execute(sid, AdminCmd::Deny { id }).unwrap();
        assert!(!other.await.unwrap());
        drop(session);
        assert!(hub.execute(sid, AdminCmd::List).is_err());
        let next = hub.online(who).unwrap();
        assert!(!hub.delegated(next.id));
        own.abort();
        wider.abort();
    }
    #[test]
    fn last_temporary_session_rotates_its_own_generation_only() {
        let hub = ApprovalHub::new("host".into());
        let mut who = client("a", &["harness"]);
        let first = hub.temporary();
        who.temporary = Some(first.1);
        let one = hub.online(who.clone()).unwrap();
        let two = hub.online(who.clone()).unwrap();
        drop(one);
        assert_eq!(first, hub.temporary());
        drop(two);
        assert_ne!(first.1, hub.temporary().1);
        assert!(hub.online(who.clone()).is_err());
        who.temporary = Some(hub.temporary().1);
        let online = hub.online(who).unwrap();
        hub.execute(None, AdminCmd::RefreshPassword).unwrap();
        let explicit = hub.temporary();
        drop(online);
        assert_eq!(hub.temporary(), explicit);
    }
    #[test]
    fn mixed_uses_rotate_once_and_approval_only_never_exposes_a_password() {
        let h = ApprovalHub::new("host".into());
        let (_, g) = h.temporary();
        let legacy = h.lease(g).unwrap();
        let online = h
            .online(Controller {
                key: "k".into(),
                client_id: "c".into(),
                temporary: Some(g),
                services: vec!["echo".into()],
            })
            .unwrap();
        drop(online);
        assert_eq!(h.temporary().1, g);
        drop(legacy);
        assert_ne!(h.temporary().1, g);
        let owner = ApprovalHub::with_mode("host".into(), AuthMode::Approve);
        let status = owner.execute(None, AdminCmd::Status).unwrap();
        assert_eq!(status["auth_mode"], "approve");
        assert!(status.get("temp_password").is_none());
        assert!(owner.execute(None, AdminCmd::RefreshPassword).is_err());
        assert!(owner.lease(owner.temporary().1).is_err());
    }
}
