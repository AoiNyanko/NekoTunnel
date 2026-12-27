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
    alive: Arc<AtomicBool>,
    shutdown: Option<oneshot::Sender<()>>,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static HANDLES: OnceLock<Mutex<HashMap<u64, BridgeEntry>>> = OnceLock::new();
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
    let result = (|| -> Result<serde_json::Value> {
        let rt = runtime()?;
        let raw = read_c_str(params_json)?;
        let params: ConnectParams = serde_json::from_str(&raw).context("invalid connect params")?;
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

        let token = hbb_common::sodiumoxide::randombytes::randombytes(32);
        let encoded = hex::encode(&token);
        let (port, path, handle) = rt.block_on(async move {
            let (mut w, cert, path) = network::dial(&cfg, &params.peer, route)
                .await
                .context("rendezvous")?;
            let handshake_timeout = if params.password.is_empty() {
                Duration::from_secs(65)
            } else {
                Duration::from_secs(15)
            };
            timeout(
                handshake_timeout,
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
            let dialer = mux::client(w)?;
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            let alive = Arc::new(AtomicBool::new(true));
            let alive_task = alive.clone();
            let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
            tokio::spawn(async move {
                let mut streams=tokio::task::JoinSet::new();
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
                    alive,
                    shutdown: Some(shutdown_tx),
                },
            );
            Ok::<_, anyhow::Error>((port, path, handle))
        })?;
        Ok(json!({ "ok": true, "handle": handle, "port": port, "path": path, "token":encoded }))
    })();
    match result {
        Ok(v) => to_c_json(v),
        Err(e) => to_c_json(json!({ "ok": false, "error": format!("{e:#}") })),
    }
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

/// Free a string returned by `neko_ensure_identity` or `neko_connect_bridge`.
#[no_mangle]
pub unsafe extern "C" fn neko_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}
