//! Minimal C-ABI FFI bridge for embedding NekoTunnel directly inside Flutter
//! apps (Windows, Android, Linux, macOS) without an external launcher or Node.js.
use crate::{
    identity::{self, Config},
    mux,
    network::{self, Route},
};
use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    os::raw::c_char,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use tokio::{
    io::AsyncReadExt,
    net::TcpListener,
    runtime::Runtime,
    sync::oneshot,
    time::{timeout, Duration},
};

struct BridgeEntry {
    dialer: mux::Dialer,
    alive: Arc<AtomicBool>,
    shutdown: Option<oneshot::Sender<()>>,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static HANDLES: OnceLock<Mutex<HashMap<u64, BridgeEntry>>> = OnceLock::new();
type PendingMap = Mutex<HashMap<u64, Option<oneshot::Sender<()>>>>;
static CONNECTS: OnceLock<PendingMap> = OnceLock::new();

struct PendingConnect(u64);
impl Drop for PendingConnect {
    fn drop(&mut self) {
        if let Some(mut pending) = CONNECTS.get().and_then(|map| map.lock().ok()) {
            pending.remove(&self.0);
        }
    }
}
fn pending_connect(id: u64) -> Result<(Option<PendingConnect>, oneshot::Receiver<()>)> {
    let (tx, rx) = oneshot::channel();
    if id == 0 {
        return Ok((None, rx));
    }
    let mut pending = CONNECTS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| anyhow!("connect registry unavailable"))?;
    anyhow::ensure!(!pending.contains_key(&id), "duplicate connect id");
    pending.insert(id, Some(tx));
    Ok((Some(PendingConnect(id)), rx))
}

/// Cancel an in-flight request by the caller's unique, nonzero connect_id.
/// A racing successful result is owned by the caller and must still be closed.
#[no_mangle]
pub extern "C" fn neko_cancel_connect(id: u64) {
    if let Some(mut pending) = CONNECTS.get().and_then(|map| map.lock().ok()) {
        // Keep the ID reserved until its guard drops. A cancelled operation
        // must not remove the registration of a newly started operation.
        if let Some(tx) = pending.get_mut(&id).and_then(Option::take) {
            let _ = tx.send(());
        }
    }
}

#[test]
fn cancellation_reserves_ids_until_cleanup() {
    let id = 42;
    let (guard, mut rx) = pending_connect(id).unwrap();
    neko_cancel_connect(id);
    neko_cancel_connect(id);
    assert_eq!(rx.try_recv(), Ok(()));
    assert!(pending_connect(id).is_err());
    drop(guard);
    let (_next, mut rx) = pending_connect(id).unwrap();
    assert!(matches!(
        rx.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

fn runtime() -> Result<&'static Runtime> {
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    hbb_common::sodiumoxide::init().map_err(|_| anyhow!("libsodium unavailable"))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let _ = RUNTIME.set(rt);
    Ok(RUNTIME.get().expect("runtime initialized"))
}

fn handles() -> &'static Mutex<HashMap<u64, BridgeEntry>> {
    HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn to_c_json(v: serde_json::Value) -> *mut c_char {
    let text = v.to_string();
    CString::new(text)
        .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"nul in response"}"#).unwrap())
        .into_raw()
}

unsafe fn read_c_str(ptr: *const c_char) -> Result<String> {
    if ptr.is_null() {
        anyhow::bail!("null pointer");
    }
    Ok(CStr::from_ptr(ptr).to_str()?.to_owned())
}

#[derive(Deserialize)]
struct ConnectParams {
    #[serde(default)]
    connect_id: u64,
    identity_path: String,
    server: String,
    relay: String,
    key: String,
    peer: String,
    password: String,
    #[serde(default)]
    otp: Option<String>,
    #[serde(default)]
    route: Option<String>,
    #[serde(default)]
    service: Option<String>,
}

fn parse_route(raw: Option<&str>) -> Route {
    match raw.unwrap_or("auto").to_ascii_lowercase().as_str() {
        "direct" => Route::Direct,
        "relay" => Route::Relay,
        "tcp" => Route::Tcp,
        _ => Route::Auto,
    }
}

/// Ensure a persistent client Ed25519 identity exists at `path`.
/// Returns JSON: `{"ok":true,"id":"...","public":"..."}` or `{"ok":false,"error":"..."}`.
#[no_mangle]
pub unsafe extern "C" fn neko_ensure_identity(path: *const c_char) -> *mut c_char {
    let result = (|| -> Result<serde_json::Value> {
        let _ = runtime()?;
        let p = read_c_str(path)?;
        let (id, public) = Config::ensure_client_identity(Path::new(&p))?;
        Ok(json!({ "ok": true, "id": id, "public": public }))
    })();
    match result {
        Ok(v) => to_c_json(v),
        Err(e) => to_c_json(json!({ "ok": false, "error": format!("{e:#}") })),
    }
}

/// Dial a NekoTunnel host, authenticate with KX v1 + controller key + password,
/// start yamux, and bind a local `127.0.0.1:<port>` TCP bridge forwarding each
/// incoming connection to the named service (default `"harness"`).
/// The returned token is private. Write its 32 hex-decoded bytes before any payload
/// on each loopback connection. The token never travels over the tunnel.
#[no_mangle]
pub unsafe extern "C" fn neko_connect_bridge(params_json: *const c_char) -> *mut c_char {
    let result = read_c_str(params_json).and_then(|raw| {
        connect_bridge(serde_json::from_str(&raw).context("invalid connect params")?)
    });
    to_c_json(result.unwrap_or_else(|e| {
        if e.is::<identity::PasswordRejected>() {
            json!({"ok":false,"error":"password rejected","code":"password_rejected"})
        } else {
            json!({"ok":false,"error":format!("{e:#}")})
        }
    }))
}

fn connect_bridge(params: ConnectParams) -> Result<serde_json::Value> {
    let rt = runtime()?;
    let (_pending, cancel) = pending_connect(params.connect_id)?;
    let _ = Config::ensure_client_identity(Path::new(&params.identity_path))?;
    let mut cfg = Config::load(Path::new(&params.identity_path))?;
    cfg.server = params.server;
    cfg.relay = params.relay;
    cfg.key = params.key;
    let route = parse_route(params.route.as_deref());
    let service = params
        .service
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "harness".to_owned());
    anyhow::ensure!(
        identity::valid_service(&service) && service != crate::approval::ADMIN_SERVICE,
        "invalid or reserved bridge service"
    );

    let token = hbb_common::sodiumoxide::randombytes::randombytes(32);
    let encoded = hex::encode(&token);
    let (port, path, handle) = rt.block_on(async move {
        let connect = async {
            let (mut w, cert, path) = network::dial(&cfg, &params.peer, route)
                .await
                .context("rendezvous")?;
            timeout(
                crate::approval::login_timeout(params.password.is_empty()),
                identity::dial(
                    &mut w,
                    &cfg,
                    &params.peer,
                    &cert,
                    &params.password,
                    params.otp,
                    false,
                ),
            )
            .await
            .context("identity timeout")??;
            Ok::<_, anyhow::Error>((mux::client(w)?, path))
        };
        let (dialer, path) = tokio::select! {
            biased;
            _=cancel, if params.connect_id!=0=>anyhow::bail!("connection cancelled"),
            result=connect=>result?,
        };
        let admin_dialer = dialer.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let alive = Arc::new(AtomicBool::new(true));
        let alive_task = alive.clone();
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let mut streams = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    _ = dialer.closed() => break,
                    Some(_)=streams.join_next(), if !streams.is_empty()=>{},
                    accepted = listener.accept(), if streams.len()<128 => {
                        let Ok((mut tcp, _)) = accepted else { break; };
                        let _ = tcp.set_nodelay(true);
                        let tx = dialer.clone();
                        let svc = service.clone();
                        let token=token.clone();
                        streams.spawn(async move {
                            if !authenticate_local(&mut tcp,&token).await{return}
                            if let Ok(mut stream) = mux::open(&tx, &svc).await {
                                let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                            }
                        });
                    }
                }
            }
            alive_task.store(false, Ordering::SeqCst);
            streams.shutdown().await;
        });
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::SeqCst);
        handles().lock().unwrap().insert(
            handle,
            BridgeEntry {
                dialer: admin_dialer,
                alive,
                shutdown: Some(shutdown_tx),
            },
        );
        Ok::<_, anyhow::Error>((port, path, handle))
    })?;
    Ok(json!({ "ok": true, "handle": handle, "port": port, "path": path, "token":encoded }))
}

async fn authenticate_local(
    socket: &mut (impl tokio::io::AsyncRead + Unpin),
    token: &[u8],
) -> bool {
    let mut buf = [0u8; 32];
    matches!(
        timeout(Duration::from_secs(3), socket.read_exact(&mut buf)).await,
        Ok(Ok(_))
    ) && hbb_common::sodiumoxide::utils::memcmp(&buf, token)
}

#[cfg(test)]
#[tokio::test]
async fn loopback_requires_token_and_preserves_payload() {
    let token = [42u8; 32];
    for mut invalid in [&b"GET / HTTP/1.1\r\n"[..], &[0u8; 32][..]] {
        assert!(!authenticate_local(&mut invalid, &token).await);
    }
    let bytes = [&token[..], b"GET /"].concat();
    let mut input = &bytes[..];
    assert!(authenticate_local(&mut input, &token).await);
    assert_eq!(input, b"GET /");
}

/// List, approve or deny requests on the existing authenticated connection.
/// Returns a JSON string owned by the caller; release with neko_string_free.
#[no_mangle]
pub unsafe extern "C" fn neko_bridge_requests(handle: u64, request: *const c_char) -> *mut c_char {
    let result = read_c_str(request).and_then(|raw| bridge_requests(handle, &raw));
    to_c_json(result.unwrap_or_else(|e| json!({"ok":false,"error":format!("{e:#}")})))
}

fn bridge_requests(handle: u64, raw: &str) -> Result<serde_json::Value> {
    let cmd = serde_json::from_str(raw)?;
    let tx = handles()
        .lock()
        .map_err(|_| anyhow!("bridge unavailable"))?
        .get(&handle)
        .filter(|entry| entry.alive.load(Ordering::SeqCst))
        .context("bridge closed")?
        .dialer
        .clone();
    runtime()?.block_on(crate::approval::remote_requests(&tx, cmd))
}

/// Returns `1` if the bridge session is still alive, `0` otherwise.
#[no_mangle]
pub extern "C" fn neko_bridge_alive(handle: u64) -> i32 {
    handles()
        .lock()
        .ok()
        .and_then(|m| m.get(&handle).map(|e| e.alive.load(Ordering::SeqCst)))
        .map_or(0, |v| if v { 1 } else { 0 })
}

/// Close and free an active bridge session.
#[no_mangle]
pub extern "C" fn neko_bridge_close(handle: u64) {
    if let Ok(mut map) = handles().lock() {
        if let Some(mut entry) = map.remove(&handle) {
            entry.alive.store(false, Ordering::SeqCst);
            if let Some(tx) = entry.shutdown.take() {
                let _ = tx.send(());
            }
        }
    }
}

/// Free a JSON string returned by any NekoTunnel FFI function.
#[no_mangle]
pub unsafe extern "C" fn neko_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

// One entry per private profile, shared across Dart isolates. A caller can only
// stop the task it started, never another application's standalone daemon.
struct HostEntry {
    task: tokio::task::JoinHandle<Result<()>>,
    ready: Arc<AtomicBool>,
    path: std::path::PathBuf,
}
static HOSTS: OnceLock<Mutex<HashMap<u64, HostEntry>>> = OnceLock::new();

fn host_command_inner(text: &str) -> Result<serde_json::Value> {
    use anyhow::ensure;
    let rt = runtime()?;
    let p: serde_json::Value = serde_json::from_str(text)?;
    let action = p["action"].as_str().context("missing host action")?;
    #[cfg(feature = "node")]
    match action {
        "cancel" => {
            neko_cancel_connect(p["connect_id"].as_u64().context("missing connect id")?);
            return Ok(json!({"ok":true}));
        }
        "identity" => {
            let (id, public) = Config::ensure_client_identity(Path::new(
                p["config"].as_str().context("missing config")?,
            ))?;
            return Ok(json!({"ok":true,"id":id,"public":public}));
        }
        "alive" | "close" | "requests" => {
            let h = p["handle"].as_u64().context("missing bridge handle")?;
            if action == "requests" {
                return bridge_requests(h, &p["request"].to_string());
            }
            if action == "close" {
                neko_bridge_close(h)
            }
            return Ok(json!({"ok":true,"alive":neko_bridge_alive(h)==1}));
        }
        _ => {}
    }
    #[cfg(feature = "node")]
    if action == "forget_device" {
        let file = Path::new(p["config"].as_str().context("missing profile")?);
        let device = p["device"].as_str().context("missing device")?;
        let _guard = rt.enter();
        crate::approval::ApprovalHub::forget_offline(file, &Config::load(file)?, device)?;
        return Ok(json!({"ok":true}));
    }
    if action == "devices" {
        let file = Path::new(p["config"].as_str().context("missing profile")?);
        let cfg = Config::load(file)?;
        return Ok(json!({"ok":true,"devices":crate::approval::ApprovalHub::history(file,&cfg)?}));
    }
    if action == "attached" {
        let file = Path::new(p["config"].as_str().context("missing profile")?);
        let active = rt
            .block_on(crate::approval::send_admin(file, json!({"cmd":"status"})))
            .is_ok();
        return Ok(json!({"ok":true,"attached":active}));
    }
    let mut hosts = HOSTS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| anyhow!("host registry unavailable"))?;
    #[cfg(feature = "node")]
    if matches!(action, "set_password" | "clear_password") {
        let path = Path::new(p["config"].as_str().context("missing profile")?).canonicalize()?;
        let mut cfg = Config::load(&path)?;
        if action == "set_password" {
            let password = p["password"].as_str().context("missing password")?;
            ensure!(
                (12..=128).contains(&password.chars().count())
                    && password.trim() == password
                    && !password.chars().any(char::is_control),
                "invalid password"
            );
            cfg.set_password(password)?;
        } else {
            // A Host needs a verifier even when only temporary passwords are used.
            // Replace the old verifier with an unretained random secret, as in prepare_harness.
            cfg.set_password(&uuid::Uuid::new_v4().to_string())?;
        }
        cfg.store(&path)?;
        return Ok(json!({"ok":true}));
    }
    #[cfg(feature = "node")]
    if action == "configure" || action == "policy" {
        let path = Path::new(p["config"].as_str().context("missing profile")?).canonicalize()?;
        ensure!(
            !hosts
                .values()
                .any(|v| v.path == path && !v.task.is_finished()),
            "stop sharing first"
        );
        let mut cfg = Config::load(&path)?;
        ensure!(cfg.can_serve(), "expected a host profile");
        if action == "policy" {
            cfg.auth_mode = serde_json::from_value(p["mode"].clone())?;
            let ids: Vec<String> = serde_json::from_value(p["ids"].clone())?;
            ensure!(ids.len() <= 128, "too many controllers");
            cfg.allowlist.enabled = p["enabled"].as_bool().context("missing policy")?;
            // Never loosen an existing public-key pin when editing an ID list.
            cfg.allowlist.ids.retain(|id, _| ids.contains(id));
            for id in ids {
                cfg.allowlist.ids.entry(id).or_default();
            }
        } else {
            cfg.import_server(p["server_config"].as_str().context("missing server")?)?;
        }
        cfg.store(&path)?;
        return Ok(json!({"ok":true}));
    }
    if action == "prepare" || action == "start" {
        let path = Path::new(p["config"].as_str().context("missing host profile")?);
        ensure!(path.is_absolute(), "use a private absolute host path");
        if action == "prepare" && !path.try_exists()? {
            Config::prepare_harness(
                path,
                p["server_config"]
                    .as_str()
                    .context("missing server configuration")?,
                p["endpoint"].as_str().context("missing IPC endpoint")?,
            )?;
        }
        let config = Config::load(path)?;
        ensure!(config.can_serve(), "expected host configuration");
        let endpoint = config
            .services
            .get("harness")
            .and_then(|s| s.strip_prefix("scoped:"))
            .context("expected scoped harness service")?;
        if let Some(expected) = p["endpoint"].as_str() {
            ensure!(expected == endpoint, "different IPC endpoint");
        }
        if action == "prepare" {
            return Ok(
                json!({"ok":true,"id":config.id,"endpoint":endpoint,"server":config.server}),
            );
        }
        let path = path.canonicalize()?;
        ensure!(
            !hosts
                .values()
                .any(|h| h.path == path && !h.task.is_finished()),
            "host is already active"
        );
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let ready = Arc::new(AtomicBool::new(false));
        let (file, flag) = (path.clone(), ready.clone());
        let task = rt.spawn(async move { crate::host::serve(&file, Some(flag)).await });
        hosts.insert(handle, HostEntry { task, ready, path });
        return Ok(json!({"ok":true,"id":config.id,"handle":handle}));
    }
    let handle = p["handle"].as_u64().context("missing host handle")?;
    if action == "stop" {
        if let Some(entry) = hosts.remove(&handle) {
            entry.task.abort();
            let _ = rt.block_on(entry.task);
        }
        return Ok(json!({"ok":true}));
    }
    let entry = hosts.get(&handle).context("unknown host handle")?;
    ensure!(
        !entry.task.is_finished(),
        "host stopped; check profile and admin socket"
    );
    let ready = entry.ready.load(Ordering::Acquire);
    if action == "ready" {
        return Ok(json!({"ok":true,"registered":ready}));
    }
    ensure!(action == "admin" && ready, "host not registered");
    let path = entry.path.clone();
    drop(hosts);
    rt.block_on(crate::approval::send_admin(&path, p["request"].clone()))
}

fn host_response(text: &str) -> serde_json::Value {
    host_command_inner(text).unwrap_or_else(|e| json!({"ok":false,"error":e.to_string()}))
}

/// Run a trusted local Host command. The result belongs to the caller.
/// # Safety
/// The request must point to a valid, NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn neko_host_command(request: *const c_char) -> *mut c_char {
    match read_c_str(request) {
        Ok(text) => to_c_json(host_response(&text)),
        Err(_) => to_c_json(json!({"ok":false,"error":"invalid host request"})),
    }
}

#[cfg(feature = "node")]
#[napi_derive::napi]
pub fn host_command(request: String) -> String {
    host_response(&request).to_string()
}

#[cfg(feature = "node")]
pub struct BridgeTask(String);

#[cfg(feature = "node")]
impl napi::Task for BridgeTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let result = serde_json::from_str(&self.0)
            .context("invalid connect params")
            .and_then(connect_bridge);
        Ok(result.unwrap_or_else(|_| json!({"ok":false})).to_string())
    }
    fn resolve(&mut self, _: napi::Env, out: String) -> napi::Result<String> {
        Ok(out)
    }
}

// A manual approval may take minutes. Never block the Host event loop on it.
#[cfg(feature = "node")]
#[napi_derive::napi]
pub fn connect_harness(request: String) -> napi::bindgen_prelude::AsyncTask<BridgeTask> {
    napi::bindgen_prelude::AsyncTask::new(BridgeTask(request))
}
