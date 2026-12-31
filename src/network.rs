//! Rendezvous and relay use the existing RustDesk server messages.
use crate::log_locale::Message as L;
use crate::{
    common, diagnostics,
    identity::{self, Config},
    kcp_stream::KcpStream,
    quic_stream, relay, transport,
};
use anyhow::{bail, ensure, Context, Result};
use hbb_common::{
    protobuf::Message,
    rendezvous_proto::{self as rv, rendezvous_message::Union as R, RendezvousMessage as Msg},
    socket_client::new_direct_udp_for_unverified,
    tcp::{new_listener, FramedStream as Wire},
    AddrMangle,
};
use std::{net::SocketAddr, sync::Arc};
use tokio::{
    net::{lookup_host, TcpListener, UdpSocket},
    sync::Semaphore,
    time::{interval, timeout, Duration},
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(7);
const DIRECT: Duration = Duration::from_secs(3);
const INCOMING_TIMEOUT: Duration = Duration::from_secs(12);
const VERSION: &str = "1.5.0";

// Explicit opt-in. Keep addresses, identity and credentials out of diagnostics.
macro_rules! route_trace {
    ($($arg:tt)*) => {
        if std::env::var_os("NEKO_TRACE_ROUTE").is_some() {
            eprintln!("route trace: {}", format_args!($($arg)*));
        }
    };
}

fn family(addr: SocketAddr) -> &'static str {
    if addr.is_ipv4() {
        "v4"
    } else {
        "v6"
    }
}

#[derive(Copy, Clone, clap::ValueEnum, Debug, PartialEq)]
pub enum Route {
    Auto,
    Direct,
    Relay,
    Tcp,
}

fn message(union: R) -> Msg {
    Msg {
        union: Some(union),
        ..Default::default()
    }
}
async fn tcp(addr: &str, pref: &str) -> Result<Wire> {
    let mut wire = transport::rendezvous(addr, pref).await?;
    wire.0.codec_mut().set_max_packet_length(65536);
    wire.set_send_timeout(10_000);
    Ok(wire)
}
async fn signalling(c: &Config) -> Result<Wire> {
    if c.protocol == "wss" {
        transport::gateway(c, false).await
    } else {
        tcp(&c.server, &c.ip_family).await
    }
}
async fn signal(s: &mut Wire) -> Result<R> {
    timeout(WAIT, async {
        loop {
            let m = Msg::parse_from_bytes(&identity::packet(s).await?)?;
            match m.union {
                Some(R::KeyExchange(_)) => continue,
                Some(x) => return Ok(x),
                _ => bail!("unexpected rendezvous packet"),
            }
        }
    })
    .await?
}
fn address(data: &[u8]) -> Result<SocketAddr> {
    ensure!(
        (1..=16).contains(&data.len()) || data.len() == 18,
        "invalid peer address"
    );
    if data.len() <= 16 {
        let mut b = [0; 16];
        b[..data.len()].copy_from_slice(data);
        let n = u128::from_le_bytes(b);
        let t = (n >> 17) & 0xffffffff;
        ensure!(
            n >> 49 >= t && (n & 0xffffff) >= (t & 0xffff),
            "invalid mapped address"
        );
    }
    let a = AddrMangle::decode(data);
    ensure!(
        a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast(),
        "bad peer endpoint"
    );
    Ok(a)
}
async fn endpoint(server: &str, v4: bool) -> Result<SocketAddr> {
    timeout(Duration::from_secs(1), lookup_host(server))
        .await??
        .find(|a| a.is_ipv4() == v4)
        .context("no matching hbbs address")
}

struct Mapping {
    socket: Arc<UdpSocket>,
    port: i32,
    encoded: bytes::Bytes,
}
// The same route probe as RustDesk's test_bind_ipv6. No packet is sent.
// This works even with an IPv4-only hbbs. Keep the selected source and port.
async fn mapping_v6() -> Result<Mapping> {
    let probe = UdpSocket::bind("[::]:0").await?;
    probe.connect("[2001:4860:4860::8888]:53").await?;
    let mut local = probe.local_addr()?;
    ensure!(public_v6(&local), "no global IPv6 route");
    local.set_port(0);
    let socket = Arc::new(UdpSocket::bind(local).await?);
    let a = socket.local_addr()?;
    Ok(Mapping {
        socket,
        port: i32::from(a.port()),
        encoded: AddrMangle::encode(a).into(),
    })
}
fn public_v6(addr: &SocketAddr) -> bool {
    matches!(addr.ip(),std::net::IpAddr::V6(ip) if ip.segments()[0]&0xe000 == 0x2000)
}
async fn mapping_v4(c: &Config) -> Result<Mapping> {
    let addr = endpoint(&c.server, true).await?;
    let (s, server) = new_direct_udp_for_unverified(&addr.to_string()).await?;
    let mut buf = [0; 512];
    let data = message(R::TestNatRequest(Default::default())).write_to_bytes()?;
    for _ in 0..2 {
        s.send_to(&data, server).await?;
        if let Ok(Ok((len, from))) =
            timeout(Duration::from_millis(350), s.recv_from(&mut buf)).await
        {
            if from != server {
                continue;
            }
            let m = Msg::parse_from_bytes(&buf[..len])?;
            let port = m.test_nat_response().port;
            if (1..=65535).contains(&port) {
                let mut encoded = m.test_nat_response().socket_addr.clone();
                if !address(&encoded).is_ok_and(|a| a.is_ipv4() && i32::from(a.port()) == port) {
                    encoded.clear();
                }
                return Ok(Mapping {
                    socket: s,
                    port,
                    encoded,
                });
            }
        }
    }
    bail!("no UDP mapping")
}
pub(crate) fn as_wire(mut s: hbb_common::Stream) -> Result<Wire> {
    match &mut s {
        hbb_common::Stream::Tcp(w) => {
            let addr = w.local_addr();
            Ok(std::mem::replace(w, Wire::from(tokio::io::empty(), addr)))
        }
        _ => bail!("expected framed transport"),
    }
}
async fn pair(c: &Config, id: &str, uuid: String, plan: &relay::Plan) -> Result<Wire> {
    Uuid::parse_str(&uuid)?;
    let mut s = transport::relay_wire(plan, &c.ip_family).await?;
    let args = rv::RequestRelay {
        licence_key: c.key.clone(),
        id: id.into(),
        uuid,
        ..Default::default()
    };
    s.send(&message(R::RequestRelay(args))).await?;
    Ok(s)
}
async fn relay_request(c: &Config, id: &str, plan: &relay::Plan) -> Result<Wire> {
    let uuid = Uuid::new_v4().to_string();
    let mut s = signalling(c).await?;
    let r = rv::RequestRelay {
        id: id.into(),
        uuid: uuid.clone(),
        relay_server: plan.node.clone(),
        secure: true,
        ..Default::default()
    };
    s.send(&message(R::RequestRelay(r))).await?;
    match signal(&mut s).await? {
        R::RelayResponse(r) if r.refuse_reason.is_empty() => pair(c, id, uuid, plan).await,
        _ => bail!("relay request refused"),
    }
}
async fn direct(
    addr: SocketAddr,
    local: SocketAddr,
    lan: bool,
    udp: Option<Arc<UdpSocket>>,
    protocol: &str,
) -> Result<(Wire, &'static str)> {
    if let Some(u) = udp {
        u.connect(addr).await?;
        if protocol == "kcp" {
            return connect_kcp(u, addr).await;
        }
        let start = tokio::time::Instant::now();
        // The RustDesk offer window is 400 ms. When NAT discovery or the
        // listener starts late, send one fresh hello on the same mapping.
        // Do not retry a handshake, login, or any application bytes.
        let stream = match quic_stream::connect_direct_with_offer(u.clone(), DIRECT).await {
            Err(e) if e.to_string() == "direct QUIC offer not received" => {
                route_trace!("{} QUIC offer timeout, retrying hello", family(addr));
                quic_stream::connect_direct_with_offer(u.clone(), DIRECT).await
            }
            result => result,
        };
        route_trace!(
            "{} QUIC connected={} elapsed={}ms",
            family(addr),
            stream.is_ok(),
            start.elapsed().as_millis()
        );
        return match stream {
            Ok(stream) => Ok((
                as_wire(stream)?,
                if addr.is_ipv6() { "quic6" } else { "quic" },
            )),
            Err(_) if protocol.is_empty() || protocol == "auto" => connect_kcp(u, addr).await,
            Err(e) => Err(e),
        };
    }
    ensure!(
        !matches!(protocol, "quic" | "kcp"),
        "peer did not offer UDP"
    );
    let bind = (!lan && local.is_ipv4() == addr.is_ipv4()).then_some(local);
    route_trace!(
        "tcp: local={} peer={} port-reuse={} lan={}",
        family(local),
        family(addr),
        bind.is_some(),
        lan
    );
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2600);
    let mut last_err = None;
    loop {
        let left = deadline
            .saturating_duration_since(tokio::time::Instant::now())
            .as_millis() as u64;
        if left == 0 {
            break;
        }
        match Wire::new(addr, bind, left.min(1200)).await {
            Ok(w) => {
                route_trace!("tcp: selected=outbound");
                return Ok((w, if lan { "lan" } else { "tcp-punch" }));
            }
            Err(e) => {
                last_err = Some(e);
                let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem < Duration::from_millis(120) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("tcp direct timeout"))).with_context(|| {
        format!(
            "tcp direct {} -> {} (lan={lan})",
            family(local),
            family(addr)
        )
    })
}

async fn connect_kcp(socket: Arc<UdpSocket>, addr: SocketAddr) -> Result<(Wire, &'static str)> {
    let stream = KcpStream::connect(socket, Duration::from_millis(1700)).await?;
    Ok((
        transport::kcp(stream)?,
        if addr.is_ipv6() { "kcp6" } else { "kcp" },
    ))
}

async fn accept_reverse(listener: TcpListener, peer: SocketAddr) -> Result<Wire> {
    loop {
        let (stream, from) = listener.accept().await?;
        if from == peer {
            stream.set_nodelay(true)?;
            let local = stream.local_addr()?;
            route_trace!("tcp: selected=inbound");
            return Ok(Wire::from(stream, local));
        }
    }
}
type DialResult = (Wire, Vec<u8>, &'static str, String);

async fn rtc_dial(c: &Config, id: &str) -> Result<DialResult> {
    let pc = crate::rtc::Peer::new(c).await?;
    let (offer, rx) = pc.offer().await?;
    let mut s = signalling(c).await?;
    s.send(&message(R::PunchHoleRequest(rv::PunchHoleRequest {
        id: id.into(),
        licence_key: c.key.clone(),
        version: VERSION.into(),
        nat_type: rv::NatType::ASYMMETRIC.into(),
        webrtc_sdp_offer: offer,
        ..Default::default()
    })))
    .await?;
    let R::PunchHoleResponse(reply) = signal(&mut s).await? else {
        bail!("no WebRTC answer")
    };
    ensure!(!reply.pk.is_empty(), "missing signed peer identity");
    pc.accept_answer(&reply.webrtc_sdp_answer).await?;
    Ok((
        pc.connected(rx).await?,
        reply.pk.to_vec(),
        "webrtc",
        String::new(),
    ))
}
async fn rtc_accept(c: &Config, request: &rv::PunchHole) -> Result<Wire> {
    let pc = crate::rtc::Peer::new(c).await?;
    let (answer, rx) = pc.answer(&request.webrtc_sdp_offer).await?;
    let mut s = signalling(c).await?;
    s.send(&message(R::PunchHoleSent(rv::PunchHoleSent {
        id: c.id.clone(),
        socket_addr: request.socket_addr.clone(),
        version: VERSION.into(),
        webrtc_sdp_answer: answer,
        relay_server: relay::selected(c, &request.relay_server)?,
        ..Default::default()
    })))
    .await?;
    pc.connected(rx).await
}

pub async fn dial(c: &Config, id: &str, route: Route) -> Result<(Wire, Vec<u8>, &'static str)> {
    let (wire, cert, path, _) = dial_with_relay(c, id, route).await?;
    Ok((wire, cert, path))
}
pub(crate) async fn dial_with_relay(c: &Config, id: &str, route: Route) -> Result<DialResult> {
    ensure!(id.len() <= 64 && !id.is_empty(), "bad ID");
    crate::server_config::validate_network(&c.ip_family, &c.protocol, &c.wss)?;
    ensure!(
        !(c.protocol == "wss" && matches!(route, Route::Direct | Route::Tcp)),
        "WSS requires a relay"
    );
    ensure!(
        !(matches!(c.protocol.as_str(), "quic" | "kcp" | "webrtc")
            && matches!(route, Route::Relay | Route::Tcp)),
        "direct protocol requires direct path"
    );
    // Only transport establishment is retried. The caller authenticates
    // once, on the selected stream. Approval is outside this time budget.
    timeout(Duration::from_secs(22), async {
        let auto = c.protocol.is_empty() || c.protocol == "auto";
        if c.protocol == "webrtc" {
            return rtc_dial(c, id).await;
        }
        let protocol = if route == Route::Tcp {
            "tcp"
        } else {
            &c.protocol
        };
        let attempt = timeout(Duration::from_secs(14), dial_inner(c, id, route, protocol)).await;
        // A stalled direct candidate can consume the entire first budget before
        // dial_inner reaches hbbr. Use the remaining deadline for relay only.
        // Never retry login or override explicit direct/protocol selections.
        if attempt.is_err() && auto && route == Route::Auto && c.wss.is_empty() {
            route_trace!("auto path deadline; reserving remaining time for relay");
            return dial_inner(c, id, Route::Relay, protocol).await;
        }
        let raw = attempt.context("rendezvous timeout").and_then(|x| x);
        if raw.is_err() && auto && !c.wss.is_empty() && matches!(route, Route::Auto | Route::Relay)
        {
            let mut via = c.clone();
            via.protocol = "wss".into();
            return dial_inner(&via, id, Route::Relay, "wss").await;
        }
        raw
    })
    .await
    .context("connection deadline")?
}

async fn dial_inner(c: &Config, id: &str, route: Route, protocol: &str) -> Result<DialResult> {
    let force = route == Route::Relay || protocol == "wss";
    let auto = protocol.is_empty() || protocol == "auto";
    let (probe, v6) = if force || protocol == "tcp" {
        (None, None)
    } else {
        let (a, b) = tokio::join!(mapping_v4(c), mapping_v6());
        (a.ok(), b.ok())
    };
    let mut s = signalling(c).await?;
    let local = s.local_addr();
    route_trace!(
        "dial: route={:?} signalling={} udp4={} explicit4={} udp6={}",
        route,
        family(local),
        probe.is_some(),
        probe.as_ref().is_some_and(|m| !m.encoded.is_empty()),
        v6.is_some()
    );
    let ph = rv::PunchHoleRequest {
        id: id.into(),
        licence_key: c.key.clone(),
        version: VERSION.into(),
        nat_type: rv::NatType::ASYMMETRIC.into(),
        udp_port: probe.as_ref().map_or(0, |v| v.port),
        socket_addr_v4: probe
            .as_ref()
            .map(|v| v.encoded.clone())
            .unwrap_or_default(),
        socket_addr_v6: v6.as_ref().map(|v| v.encoded.clone()).unwrap_or_default(),
        force_relay: force,
        ..Default::default()
    };
    // The host may complete TCP preflight before hbbs sends its reply.
    // Reserve only the signalling endpoint, and never require port reuse.
    let reverse = if (protocol == "tcp" || (auto && probe.is_none() && !force))
        && !local.ip().is_unspecified()
    {
        let listener = new_listener(local, true).await.ok();
        route_trace!("tcp: reverse-listening={}", listener.is_some());
        listener
    } else {
        None
    };
    s.send(&message(R::PunchHoleRequest(ph))).await?;
    let reply = signal(&mut s).await?;
    drop(s);
    match reply {
        R::RelayResponse(r) => {
            ensure!(
                !r.pk().is_empty() && r.refuse_reason.is_empty(),
                "missing relay identity"
            );
            let pk = r.pk().to_vec();
            if !force {
                if let Some((w, path)) = try_v6(v6, &r.socket_addr_v6, local, protocol).await {
                    return Ok((w, pk, path, String::new()));
                }
            }
            ensure!(
                force || (route == Route::Auto && matches!(protocol, "" | "auto" | "tcp")),
                "direct unavailable"
            );
            let plan = relay::plan(c, &r.relay_server)?;
            Ok((pair(c, id, r.uuid, &plan).await?, pk, plan.path, plan.node))
        }
        R::PunchHoleResponse(p) => {
            ensure!(
                !p.pk.is_empty(),
                "no signed peer identity (offline, login required or invalid server key): {:?}",
                p.failure
            );
            route_trace!(
                "reply: udp={} lan={} peer6={}",
                p.is_udp,
                p.is_local(),
                !p.socket_addr_v6.is_empty()
            );
            if !force {
                let primary = async {
                    let a = address(&p.socket_addr)?;
                    if p.is_local() && matches!(protocol, "quic" | "kcp") {
                        let (socket, _) = new_direct_udp_for_unverified(&a.to_string()).await?;
                        return direct(a, local, true, Some(socket), protocol).await;
                    }
                    let u = if p.is_udp {
                        ensure!(a.is_ipv4(), "unexpected UDP family");
                        Some(probe.context("unrequested UDP path")?.socket)
                    } else {
                        None
                    };
                    if let Some(listener) = reverse
                        .filter(|_| !p.is_udp && !p.is_local() && a.is_ipv4() == local.is_ipv4())
                    {
                        return tokio::select! {
                            biased;
                            Ok(w)=accept_reverse(listener,a)=>Ok((w,"tcp-punch")),
                            result=direct(a,local,false,None,protocol)=>result,
                        };
                    }
                    direct(a, local, p.is_local(), u, protocol).await
                };
                let secondary = try_v6(v6, &p.socket_addr_v6, local, protocol);
                // A host accepts one transport for this request. Never race
                // two successful handshakes into that one approval slot.
                let attempt = if c.ip_family == "ipv4" {
                    match primary.await {
                        Ok(x) => Ok(x),
                        Err(e) => secondary.await.ok_or(e),
                    }
                } else {
                    match secondary.await {
                        Some(x) => Ok(x),
                        None => primary.await,
                    }
                };
                match attempt {
                    Ok((w, path)) => return Ok((w, p.pk.to_vec(), path, String::new())),
                    Err(e) if auto => {
                        route_trace!("direct path failed; attempting WebRTC");
                        let rtc = timeout(Duration::from_secs(4), rtc_dial(c, id)).await;
                        if let Ok(Ok(stream)) = rtc {
                            return Ok(stream);
                        }
                        if route == Route::Direct {
                            return Err(e);
                        }
                    }
                    Err(e) if route != Route::Auto || matches!(protocol, "quic" | "kcp") => {
                        return Err(e)
                    }
                    Err(_) => {}
                }
            }
            ensure!(force || route == Route::Auto, "no direct candidate");
            let plan = relay::plan(c, &p.relay_server)?;
            Ok((
                relay_request(c, id, &plan).await?,
                p.pk.to_vec(),
                plan.path,
                plan.node,
            ))
        }
        _ => bail!("unexpected punch reply"),
    }
}

// During simultaneous UDP open one router can send ICMP port-unreachable
// before the other peer has created its mapping. Only tolerate it while
// waiting for a QUIC hello on this single requested, time-limited tuple.
fn punch_io(r: std::io::Result<usize>) -> std::io::Result<Option<usize>> {
    match r {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::ConnectionReset
            ) =>
        {
            Ok(None)
        }
        other => other.map(Some),
    }
}
async fn try_v6(
    mapping: Option<Mapping>,
    encoded: &[u8],
    local: SocketAddr,
    protocol: &str,
) -> Option<(Wire, &'static str)> {
    let socket = mapping?.socket;
    let addr = address(encoded).ok().filter(public_v6)?;
    // Complete one path before starting the next: the host accepts a single wire.
    direct(addr, local, false, Some(socket), protocol)
        .await
        .ok()
}

async fn accept_quic(s: Arc<UdpSocket>, peer: SocketAddr) -> Result<Wire> {
    accept_udp(s, peer, None).await
}

fn kcp_syn(bytes: &[u8]) -> bool {
    use kcp_sys::packet_def::{KcpPacket, KcpPacketHeader};
    bytes.len() >= std::mem::size_of::<KcpPacketHeader>()
        && KcpPacket::from(bytes::BytesMut::from(bytes))
            .header()
            .is_syn()
}

async fn accept_udp(
    s: Arc<UdpSocket>,
    peer: SocketAddr,
    mut initial: Option<bytes::BytesMut>,
) -> Result<Wire> {
    s.connect(peer).await?;
    route_trace!("{} QUIC listening", family(peer));
    let probe = common::probe(hbb_common::rand::random());
    let mut tick = interval(Duration::from_millis(120));
    let mut data = [0; 2048];
    loop {
        tokio::select! {
            _=tick.tick()=>{punch_io(s.send(&probe).await)?;}
            n=async {
                if let Some(first)=initial.take() {
                    data[..first.len()].copy_from_slice(&first);
                    Ok(first.len())
                } else {s.recv(&mut data).await}
            }=>{
                let Some(n)=punch_io(n)? else {continue};
                let bytes=&data[..n];
                if let Some(tid)=common::quic_hello_tid(bytes){
                    route_trace!("{} QUIC hello received",family(peer));
                    match quic_stream::accept_direct_after_hello(s.clone(),peer,tid,DIRECT).await?{
                        quic_stream::DirectQuicAccept::Quic(q)=>return as_wire(q),
                        quic_stream::DirectQuicAccept::FallbackKcp(packet)=>{
                            return transport::kcp(KcpStream::accept(s,DIRECT,packet).await?)
                        }
                    }
                }
                if kcp_syn(bytes) {
                    return transport::kcp(KcpStream::accept(s,DIRECT,Some(bytes.into())).await?)
                }
                if let Some(ack)=common::ack(bytes){punch_io(s.send(&ack).await)?;}
            }
        }
    }
}
fn permissions(event: &R) -> u64 {
    match event {
        R::RequestRelay(r) => r.control_permissions.as_ref(),
        R::PunchHole(p) => p.control_permissions.as_ref(),
        R::FetchLocalAddr(f) => f.control_permissions.as_ref(),
        _ => None,
    }
    .map_or(u64::MAX, |p| p.permissions)
}
async fn accept_tcp_punch(local: SocketAddr, peer: Option<SocketAddr>) -> Result<Wire> {
    let listener = new_listener(local, true).await.ok();
    route_trace!(
        "tcp: local={} listening={} punching={}",
        family(local),
        listener.is_some(),
        peer.is_some()
    );
    let Some(peer_addr) = peer else {
        let listener = listener.context("failed to bind LAN listener")?;
        let (t, _) = listener.accept().await?;
        t.set_nodelay(true)?;
        return Ok(Wire::from(t, local));
    };
    let accept = async {
        let Some(listener) = listener else {
            return std::future::pending::<Result<Wire>>().await;
        };
        loop {
            match listener.accept().await {
                Ok((t, _)) => {
                    route_trace!("tcp: accepted");
                    t.set_nodelay(true)?;
                    return Ok(Wire::from(t, local));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    };
    let punch = async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        loop {
            let left = deadline
                .saturating_duration_since(tokio::time::Instant::now())
                .as_millis() as u64;
            if left == 0 {
                return std::future::pending::<Result<Wire>>().await;
            }
            match Wire::new(peer_addr, Some(local), left.min(800)).await {
                Ok(w) => {
                    route_trace!("tcp: outbound punch connected");
                    return Ok(w);
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(120)).await,
            }
        }
    };
    tokio::select! {
        r = accept => r,
        r = punch => r,
    }
}
fn udp_v4(p: &rv::PunchHole) -> Option<SocketAddr> {
    if let Some(a) = address(&p.socket_addr_v4).ok().filter(SocketAddr::is_ipv4) {
        return Some(a);
    }
    let mut peer = address(&p.socket_addr).ok().filter(SocketAddr::is_ipv4)?;
    let port = u16::try_from(p.udp_port).ok()?;
    if port == 0 {
        return None;
    }
    peer.set_port(port);
    Some(peer)
}
async fn incoming(c: &Config, event: R) -> Result<Wire> {
    // WSS signalling suppresses peer probes. A relay can have its own explicit transport.
    if c.protocol == "wss" {
        match event {
            R::FetchLocalAddr(f) => {
                return relay_offer(c, f.socket_addr, Default::default(), &f.relay_server).await
            }
            R::PunchHole(p) => {
                return relay_offer(c, p.socket_addr, Default::default(), &p.relay_server).await
            }
            _ => return incoming_primary(c, event, Default::default()).await,
        }
    }
    if let R::PunchHole(ref p) = event {
        if !p.force_relay && p.webrtc_sdp_offer.starts_with("webrtc://") {
            return rtc_accept(c, p).await;
        }
    }
    let raw = match &event {
        R::PunchHole(p) if !p.force_relay => Some(&p.socket_addr_v6),
        R::FetchLocalAddr(f) => Some(&f.socket_addr_v6),
        _ => None,
    };
    if let Some(peer) = raw.and_then(|b| address(b).ok()).filter(public_v6) {
        if let Ok((socket, _)) = new_direct_udp_for_unverified(&peer.to_string()).await {
            if socket.connect(peer).await.is_ok() {
                let local = socket.local_addr()?;
                if !public_v6(&local) {
                    return incoming_primary(c, event, Default::default()).await;
                }
                let encoded = AddrMangle::encode(local).into();
                let primary = incoming_primary(c, event, encoded);
                tokio::pin!(primary);
                return tokio::select! {
                    r=&mut primary=>r,
                    r=accept_quic(socket,peer)=>match r{Ok(w)=>Ok(w),Err(_)=>primary.await}
                };
            }
        }
    }
    incoming_primary(c, event, Default::default()).await
}

async fn passive(c: &Config, reply: Msg) -> Result<Wire> {
    let mut s = signalling(c).await?;
    let local = s.local_addr();
    s.send(&reply).await?;
    drop(s);
    accept_tcp_punch(local, None).await
}
async fn relay_offer(
    c: &Config,
    socket_addr: bytes::Bytes,
    v6: bytes::Bytes,
    offered: &str,
) -> Result<Wire> {
    let plan = relay::plan(c, offered)?;
    let uuid = Uuid::new_v4().to_string();
    let mut s = signalling(c).await?;
    let mut reply = rv::RelayResponse {
        socket_addr,
        socket_addr_v6: v6,
        uuid: uuid.clone(),
        relay_server: plan.node.clone(),
        version: VERSION.into(),
        ..Default::default()
    };
    reply.set_id(c.id.clone());
    s.send(&message(R::RelayResponse(reply))).await?;
    pair(c, &c.id, uuid, &plan).await
}

async fn accept_lan_udp(socket: Arc<UdpSocket>) -> Result<Wire> {
    let mut packet = [0; 2048];
    loop {
        let (size, peer) = socket.recv_from(&mut packet).await?;
        let data = &packet[..size];
        if common::quic_hello_tid(data).is_some() || kcp_syn(data) {
            return accept_udp(socket, peer, Some(data.into())).await;
        }
    }
}

async fn incoming_primary(c: &Config, event: R, v6: bytes::Bytes) -> Result<Wire> {
    let (mut s, reply, punch_peer) = match event {
        R::RequestRelay(r) => {
            ensure!(
                r.secure && Uuid::parse_str(&r.uuid).is_ok(),
                "invalid relay request"
            );
            let mut s = signalling(c).await?;
            s.send(&message(R::RelayResponse(rv::RelayResponse {
                socket_addr: r.socket_addr,
                version: VERSION.into(),
                ..Default::default()
            })))
            .await?;
            return pair(c, &c.id, r.uuid, &relay::plan(c, &r.relay_server)?).await;
        }
        R::PunchHole(p) => {
            let target = udp_v4(&p);
            let raw = address(&p.socket_addr)?;
            route_trace!(
                "incoming: peer={} udp4={} explicit4={} peer6={} local6={}",
                family(raw),
                target.is_some(),
                !p.socket_addr_v4.is_empty(),
                !p.socket_addr_v6.is_empty(),
                !v6.is_empty()
            );
            let udp = if let Some(addr) = target {
                if let Ok(server) = endpoint(&c.server, true).await {
                    new_direct_udp_for_unverified(&server.to_string())
                        .await
                        .ok()
                        .map(|(s, h)| (s, h, addr))
                } else {
                    None
                }
            } else {
                None
            };
            if p.force_relay
                || (udp.is_none()
                    && (p.udp_port > 0
                        || !p.socket_addr_v4.is_empty()
                        || p.nat_type.enum_value() == Ok(rv::NatType::SYMMETRIC)))
            {
                return relay_offer(c, p.socket_addr, v6, &p.relay_server).await;
            }
            let reply = message(R::PunchHoleSent(rv::PunchHoleSent {
                id: c.id.clone(),
                socket_addr: p.socket_addr,
                socket_addr_v6: v6,
                relay_server: relay::selected(c, &p.relay_server)?,
                version: VERSION.into(),
                nat_type: rv::NatType::ASYMMETRIC.into(),
                ..Default::default()
            }));
            if let Some((socket, hbbs, peer)) = udp {
                socket.send_to(&reply.write_to_bytes()?, hbbs).await?;
                return accept_quic(socket, peer).await;
            }
            let addr = raw;
            let s = match endpoint(&c.server, addr.is_ipv4()).await {
                Ok(hbbs) => tcp(&hbbs.to_string(), &c.ip_family).await?,
                Err(_) => {
                    // No matching local TCP family. Still answer and accept a passive connection.
                    return passive(c, reply).await;
                }
            };
            // Open the NAT mapping before hbbs signals the controller.
            let probe = Wire::new(addr, Some(s.local_addr()), 35).await;
            route_trace!("tcp: preflight connected={}", probe.is_ok());
            if let Ok(wire) = probe {
                // A successful simultaneous open already owns the tuple. Closing
                // it and reopening can leave the other side with a dead stream.
                let mut s = s;
                s.send(&reply).await?;
                return Ok(wire);
            }
            (s, reply, Some(addr))
        }
        R::FetchLocalAddr(f) => {
            let s = signalling(c).await?;
            let msg = message(R::LocalAddr(rv::LocalAddr {
                id: c.id.clone(),
                version: VERSION.into(),
                socket_addr: f.socket_addr,
                socket_addr_v6: v6,
                local_addr: AddrMangle::encode(s.local_addr()).into(),
                relay_server: relay::selected(c, &f.relay_server)?,
                ..Default::default()
            }));
            (s, msg, None)
        }
        _ => bail!("unexpected event"),
    };
    let addr = s.local_addr();
    // HBBS supplies a single LAN endpoint. Offer a UDP listener on the
    // same ephemeral port for clients selecting KCP or QUIC explicitly.
    let lan_udp = if punch_peer.is_none() {
        UdpSocket::bind(addr).await.ok()
    } else {
        None
    };
    s.send(&reply).await?;
    drop(s);
    if let Some(socket) = lan_udp {
        let tcp = accept_tcp_punch(addr, None);
        tokio::pin!(tcp);
        return tokio::select! {
            r=&mut tcp=>r,
            r=accept_lan_udp(Arc::new(socket))=>match r {Ok(w)=>Ok(w), Err(_)=>tcp.await}
        };
    }
    accept_tcp_punch(addr, punch_peer).await
}
enum Broker {
    Udp(Arc<UdpSocket>),
    Wss(Wire),
}
impl Broker {
    async fn send(&mut self, data: &[u8]) -> Result<()> {
        match self {
            Self::Udp(socket) => {
                socket.send(data).await?;
            }
            Self::Wss(w) => w.send_bytes(bytes::Bytes::copy_from_slice(data)).await?,
        }
        Ok(())
    }
    async fn recv(&mut self, buf: &mut [u8]) -> Result<usize> {
        match self {
            Self::Udp(socket) => Ok(socket.recv(buf).await?),
            Self::Wss(w) => {
                let packet = w.next().await.context("gateway closed")??;
                ensure!(packet.len() <= buf.len(), "oversized signal");
                buf[..packet.len()].copy_from_slice(&packet);
                Ok(packet.len())
            }
        }
    }
}

async fn register(
    broker: &mut Broker,
    pk: &[u8],
    buf: &mut [u8],
) -> Result<rv::RegisterPkResponse> {
    broker.send(pk).await?;
    loop {
        let n = broker.recv(buf).await?;
        if let Ok(Msg {
            union: Some(R::RegisterPkResponse(r)),
            ..
        }) = Msg::parse_from_bytes(&buf[..n])
        {
            return Ok(r);
        }
    }
}
async fn open_broker(
    c: &Config,
    pk: &[u8],
    buf: &mut [u8],
) -> Result<(Broker, rv::RegisterPkResponse)> {
    if c.protocol != "wss" {
        let endpoints = transport::ordered(&c.server, &c.ip_family)
            .await
            .unwrap_or_default();
        let alternate = endpoints
            .first()
            .and_then(|a| endpoints.iter().find(|b| b.is_ipv4() != a.is_ipv4()));
        for addr in endpoints
            .first()
            .into_iter()
            .chain(alternate)
            .cycle()
            .take(3)
        {
            let Ok((s, addr)) = new_direct_udp_for_unverified(&addr.to_string()).await else {
                continue;
            };
            if s.connect(addr).await.is_err() {
                continue;
            }
            let mut b = Broker::Udp(s);
            let step = timeout(Duration::from_millis(1850), register(&mut b, pk, buf)).await;
            if let Ok(Ok(reply)) = step {
                return Ok((b, reply));
            }
        }
    }
    ensure!(
        !c.wss.is_empty() && matches!(c.protocol.as_str(), "" | "auto" | "wss"),
        "hbbs UDP registration unavailable"
    );
    let mut b = Broker::Wss(transport::gateway(c, false).await?);
    let reply = timeout(WAIT, register(&mut b, pk, buf)).await??;
    Ok((b, reply))
}

pub async fn listen(
    c: Arc<Config>,
    tx: tokio::sync::mpsc::Sender<(Wire, u64)>,
    ready: Option<Arc<std::sync::atomic::AtomicBool>>,
) -> Result<()> {
    listen_observed(c, tx, ready, &mut diagnostics::Incident::default()).await
}

pub(crate) const REGISTRATION: L = L::Registration;
pub(crate) async fn listen_observed(
    c: Arc<Config>,
    tx: tokio::sync::mpsc::Sender<(Wire, u64)>,
    ready: Option<Arc<std::sync::atomic::AtomicBool>>,
    registration: &mut diagnostics::Incident,
) -> Result<()> {
    crate::server_config::validate_network(&c.ip_family, &c.protocol, &c.wss)?;
    let pk = message(R::RegisterPk(rv::RegisterPk {
        id: c.id.clone(),
        uuid: Uuid::parse_str(&c.uuid)?.as_bytes().to_vec().into(),
        pk: c.pk()?.0.to_vec().into(),
        ..Default::default()
    }))
    .write_to_bytes()?;
    let heartbeat = message(R::RegisterPeer(rv::RegisterPeer {
        id: c.id.clone(),
        ..Default::default()
    }))
    .write_to_bytes()?;
    // This buffer lives across awaits in the CLI's main future.
    let mut buf = vec![0; 65536];
    let (mut socket, response) = open_broker(&c, &pk, &mut buf).await?;
    ensure!(
        response.result.enum_value() == Ok(rv::register_pk_response::Result::OK),
        "hbbs registration refused: {:?}",
        response.result
    );
    let ws = matches!(&socket, Broker::Wss(_));
    registration.recovered(REGISTRATION);
    diagnostics::debug(REGISTRATION, if ws { L::ViaWss } else { L::ViaUdp });
    let mut c = c;
    if ws {
        Arc::make_mut(&mut c).protocol = "wss".into()
    }
    if let Some(flag) = &ready {
        flag.store(true, std::sync::atomic::Ordering::Release);
    } else {
        println!("READY registered");
    }
    let slots = Arc::new(Semaphore::new(24));
    let mut tick = interval(Duration::from_secs(10));
    let mut incoming_tasks = tokio::task::JoinSet::new();
    let mut offers = relay::Offers::default();
    let mut registered = true;
    let mut missed = 0;
    let api_task = tokio::spawn(crate::api::run(c.clone()));
    struct AbortOnDrop(tokio::task::JoinHandle<()>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _api_guard = AbortOnDrop(api_task);
    loop {
        tokio::select! {
            _=incoming_tasks.join_next(), if !incoming_tasks.is_empty()=>{},
            _=tick.tick()=>{
                ensure!(missed<5,"hbbs unreachable");
                if ws {missed+=1;continue;}
                socket.send(if registered{&heartbeat}else{&pk}).await?;
                missed+=1;
            }
            n=socket.recv(&mut buf)=>{
                let n=n?;
                // A registered HBBS WebSocket uses empty binary frames for
                // heartbeat. RegisterPeer here would terminate the WS route.
                if ws { missed=0; if n==0 {socket.send(&[]).await?;continue} }
                let Ok(m)=Msg::parse_from_bytes(&buf[..n]) else{continue};
                match m.union{
                    Some(R::RegisterPeerResponse(r))=>{
                        missed=0;
                        if r.request_pk && !ws {registered=false;socket.send(&pk).await?;}
                    }
                    Some(R::RegisterPkResponse(r))=>{
                        ensure!(r.result.enum_value()==Ok(rv::register_pk_response::Result::OK),"hbbs registration refused: {:?}",r.result);
                        missed=0;
                        if !registered {
                            registered=true;
                            let _ = socket.send(&heartbeat).await;
                        }
                    },
                    Some(r@(R::PunchHole(_)|R::FetchLocalAddr(_)|R::RequestRelay(_)))=>{
                        let policy=permissions(&r);
                        if policy & ((1<<7)|(1<<3)|(1<<6))==0{continue}
                        match &r {
                            R::PunchHole(p) => offers.note(&p.relay_server),
                            R::FetchLocalAddr(f) => offers.note(&f.relay_server),
                            R::RequestRelay(req) if !offers.allows(&c,&req.relay_server) => continue,
                            _ => {}
                        }
                        let Ok(slot)=slots.clone().try_acquire_owned() else {continue};
                        let (c,tx)=(c.clone(),tx.clone());
                        incoming_tasks.spawn(async move{
                            let _slot=slot;
                            let stage=match &r {
                                R::RequestRelay(_)=>L::RelayRequest,
                                _ if c.protocol=="wss"=>L::Wss,
                                R::PunchHole(p) if p.force_relay=>L::Relay,
                                R::PunchHole(p) if p.webrtc_sdp_offer.starts_with("webrtc://")=>L::Rtc,
                                R::FetchLocalAddr(_)=>L::Lan,
                                _=>L::Punch,
                            };
                            match timeout(INCOMING_TIMEOUT,incoming(&c,r)).await{
                                Ok(Ok(w))=>{let _=tx.send((w,policy)).await;}
                                Ok(Err(e))=>diagnostics::stream_error!(stage, e),
                                Err(_)=>diagnostics::warning!(stage, "{}", L::IncomingTimeout.count(INCOMING_TIMEOUT.as_secs()))
                            }
                        });
                    }
                    _=>{}
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    include!("transport_tests.rs");
    #[test]
    fn prefer_explicit_v4_and_never_rewrite_v6() {
        let v4 = "192.0.2.4:32001".parse().unwrap();
        let v6 = "[2001:db8::1]:4444".parse().unwrap();
        for addr in [v6, "192.0.2.6:21116".parse().unwrap()] {
            let mut p = rv::PunchHole {
                socket_addr: AddrMangle::encode(addr).into(),
                socket_addr_v4: AddrMangle::encode(v4).into(),
                udp_port: 53001,
                ..Default::default()
            };
            assert_eq!(udp_v4(&p), Some(v4));
            p.socket_addr_v4.clear();
            assert_eq!(
                udp_v4(&p),
                addr.is_ipv4().then_some(SocketAddr::new(addr.ip(), 53001))
            );
        }
    }
    #[tokio::test]
    async fn late_quic_listener_uses_same_udp_mapping() {
        let host = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let client = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let local = client.local_addr().unwrap();
        let peer = host.local_addr().unwrap();
        let server = async {
            tokio::time::sleep(Duration::from_millis(510)).await;
            accept_quic(host, local).await
        };
        let (server, client) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(server, direct(peer, local, false, Some(client), "auto"))
        })
        .await
        .unwrap();
        server.unwrap();
        assert_eq!(client.unwrap().1, "quic");
    }
    #[tokio::test]
    async fn v6_local_quic() {
        let Ok(host) = UdpSocket::bind("[::1]:0").await else {
            return;
        };
        let client = UdpSocket::bind("[::1]:0").await.unwrap();
        let local = client.local_addr().unwrap();
        let target = host.local_addr().unwrap();
        assert!(!public_v6(&target));
        assert!(public_v6(&"[2606:4700::1]:50000".parse().unwrap()));
        let result = timeout(Duration::from_secs(5), async {
            tokio::join!(
                accept_quic(Arc::new(host), local),
                direct(target, local, false, Some(Arc::new(client)), "auto")
            )
        })
        .await
        .unwrap();
        result.0.unwrap();
        result.1.unwrap();
    }
}
