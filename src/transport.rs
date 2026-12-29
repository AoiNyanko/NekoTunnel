//! Transport adapters. Wire always carries exactly one RustDesk frame per
//! logical record, irrespective of the underlying carrier.
use crate::{identity::Config, kcp_stream::KcpStream};
use anyhow::{bail, ensure, Context, Result};
use futures::{SinkExt, StreamExt};
use hbb_common::{
    bytes_codec::BytesCodec,
    tcp::{DynTcpStream, FramedStream as Wire},
};
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    task::{Context as TaskContext, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{lookup_host, TcpStream},
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    WebSocketStream,
};
use tokio_util::codec::Framed;

pub(crate) const CONNECT: Duration = Duration::from_millis(5500);
pub(crate) const STAGGER: Duration = Duration::from_millis(180);

pub(crate) async fn ordered(server: &str, pref: &str) -> Result<Vec<SocketAddr>> {
    let mut list: Vec<_> = timeout(Duration::from_secs(2), lookup_host(server))
        .await??
        .collect();
    ensure!(!list.is_empty(), "no server address");
    match pref {
        "ipv4" => list.sort_by_key(SocketAddr::is_ipv6),
        "ipv6" => list.sort_by_key(SocketAddr::is_ipv4),
        _ => {}
    }
    Ok(list)
}

// Resolve each service independently. A dual-stack rendezvous server's
// winning family must not force the family of a relay or vice versa.
async fn first<T, Fut>(
    server: &str,
    pref: &str,
    remote_hint: bool,
    connect: impl Fn(SocketAddr) -> Fut,
) -> Result<T>
where
    Fut: std::future::Future<Output = Result<T>>,
{
    let mut addrs = ordered(server, pref).await?;
    if remote_hint {
        // A forwarded relay address may originate at the other peer. Check
        // the exact IP we dial; private relays require a local rule or pin.
        addrs.retain(|addr| public_relay(addr.ip()));
        ensure!(
            !addrs.is_empty(),
            "non-public relay requires an explicit local rule"
        );
    }
    let primary = addrs[0].is_ipv4();
    let try_family = |v4| {
        let list = &addrs;
        let connect = &connect;
        async move {
            for addr in list.iter().filter(|a| a.is_ipv4() == v4) {
                if let Ok(Ok(t)) = timeout(Duration::from_secs(3), connect(*addr)).await {
                    return Ok(t);
                }
            }
            bail!("TCP endpoint unreachable")
        }
    };
    timeout(CONNECT, async {
        let first = try_family(primary);
        tokio::pin!(first);
        tokio::select! {
            r = &mut first => if r.is_ok() { return r; } else { return try_family(!primary).await; },
            _ = sleep(STAGGER) => {},
        }
        let other = try_family(!primary);
        tokio::pin!(other);
        tokio::select! {
            r = &mut first => if r.is_ok() { r } else { other.await },
            r = &mut other => if r.is_ok() { r } else { first.await },
        }
    }).await?
}

// Rendezvous sockets need the same address reuse flags as the punch socket.
pub(crate) async fn rendezvous(server: &str, pref: &str) -> Result<Wire> {
    first(server, pref, false, |addr| Wire::new(addr, None, 3000)).await
}

fn public_relay(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(v) => {
            let [a, b, _, _] = v.octets();
            a != 0
                && a < 224
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_private()
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 198 && (18..=19).contains(&b))
        }
        std::net::IpAddr::V6(v) => v.segments()[0] & 0xe000 == 0x2000,
    }
}

pub(crate) async fn first_tcp(server: &str, pref: &str) -> Result<TcpStream> {
    tcp_socket(server, pref, false).await
}
async fn tcp_socket(server: &str, pref: &str, remote_hint: bool) -> Result<TcpStream> {
    first(server, pref, remote_hint, |addr| async move {
        let socket = TcpStream::connect(addr).await?;
        socket.set_nodelay(true)?;
        Ok(socket)
    })
    .await
}

pub(crate) async fn relay_wire(plan: &crate::relay::Plan, pref: &str) -> Result<Wire> {
    if let Some(url) = &plan.url {
        let tls = if url.scheme() == "wss" {
            Some(crate::api::tls_config()?)
        } else {
            None
        };
        return web_socket(url, pref, plan.remote_hint, tls).await;
    }
    let mut wire = first(&plan.node, pref, plan.remote_hint, |addr| {
        Wire::new(addr, None, 3000)
    })
    .await?;
    wire.0.codec_mut().set_max_packet_length(65536);
    wire.set_send_timeout(10_000);
    Ok(wire)
}

pub(crate) async fn gateway(c: &Config, relay: bool) -> Result<Wire> {
    gateway_with_tls(c, relay, crate::api::tls_config()?).await
}

pub(crate) async fn gateway_with_tls(
    c: &Config,
    relay: bool,
    tls: std::sync::Arc<rustls::ClientConfig>,
) -> Result<Wire> {
    crate::server_config::validate_network(&c.ip_family, "wss", &c.wss)?;
    let mut url = url::Url::parse(&c.wss)?;
    url.set_path(if relay { "/ws/relay" } else { "/ws/id" });
    web_socket(&url, &c.ip_family, false, Some(tls)).await
}

async fn web_socket(
    url: &url::Url,
    pref: &str,
    remote_hint: bool,
    tls: Option<std::sync::Arc<rustls::ClientConfig>>,
) -> Result<Wire> {
    let host = url.host_str().context("missing WebSocket host")?;
    let endpoint = format!(
        "{}:{}",
        host,
        url.port_or_known_default().context("missing WSS port")?
    );
    let socket = tcp_socket(&endpoint, pref, remote_hint).await?;
    let local = socket.local_addr()?;
    let config = WebSocketConfig::default()
        .max_frame_size(Some(FRAME))
        .max_message_size(Some(FRAME));
    timeout(CONNECT, async {
        let stream = if let Some(tls) = tls {
            let name =
                rustls::pki_types::ServerName::try_from(host.trim_matches(['[', ']']).to_owned())?;
            tokio_tungstenite::MaybeTlsStream::Rustls(
                tokio_rustls::TlsConnector::from(tls)
                    .connect(name, socket)
                    .await
                    .context("TLS certificate or handshake")?,
            )
        } else {
            ensure!(url.scheme() == "ws", "TLS required");
            tokio_tungstenite::MaybeTlsStream::Plain(socket)
        };
        let (ws, _) = client_async_with_config(url.as_str(), stream, Some(config))
            .await
            .context("WebSocket upgrade")?;
        Ok::<_, anyhow::Error>(ws_wire(ws, local))
    })
    .await?
}

// A WebSocket binary message corresponds to a decoded RustDesk packet. In
// particular hbbr retains framing on a raw TCP leg when the other leg uses WS.
const FRAME: usize = 65536 + 16;
fn ws_wire<T: AsyncRead + AsyncWrite + Send + Unpin + 'static>(
    ws: WebSocketStream<T>,
    local: SocketAddr,
) -> Wire {
    let (user, pump) = tokio::io::duplex(256 * 1024);
    let mut codec = BytesCodec::new();
    codec.set_max_packet_length(FRAME);
    let (mut up, mut down) = ws.split();
    let (mut tx, mut rx) = Framed::new(pump, codec).split();
    tokio::spawn(async move {
        let outbound = async {
            while let Some(data) = rx.next().await {
                timeout(
                    Duration::from_secs(15),
                    up.send(Message::Binary(data?.freeze())),
                )
                .await??;
            }
            let _ = timeout(Duration::from_secs(1), up.close()).await;
            Ok::<_, anyhow::Error>(())
        };
        let inbound = async {
            while let Some(data) = down.next().await {
                match data? {
                    Message::Binary(b) => tx.send(b).await?,
                    Message::Close(_) => break,
                    Message::Ping(_) | Message::Pong(_) => continue,
                    _ => bail!("expected binary WebSocket"),
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! { _=outbound=>{}, _=inbound=>{} }
    });
    let mut wire = Wire::from(user, local);
    wire.0.codec_mut().set_max_packet_length(65536);
    wire.set_send_timeout(10_000);
    wire
}

// FramedStream's inner IO survives the encrypted mux split. Keep the endpoint
// guard there rather than in the handshake future, whose drop terminates KCP.
struct KcpIo {
    io: DynTcpStream,
    _guard: KcpStream,
}
impl AsyncRead for KcpIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}
impl AsyncWrite for KcpIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
pub(crate) fn kcp((guard, s): (KcpStream, hbb_common::Stream)) -> Result<Wire> {
    let wire = crate::network::as_wire(s)?;
    let addr = wire.local_addr();
    Ok(Wire::from(
        KcpIo {
            io: wire.0.into_inner(),
            _guard: guard,
        },
        addr,
    ))
}
