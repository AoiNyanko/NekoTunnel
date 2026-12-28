//! Rendezvous and relay use the existing RustDesk server messages.
use crate::{
    common,
    identity::{self, Config},
    quic_stream,
};
use anyhow::{bail, ensure, Context, Result};
use hbb_common::{
    protobuf::Message,
    rendezvous_proto::{self as rv, rendezvous_message::Union as R, RendezvousMessage as Msg},
    socket_client::{connect_tcp, new_direct_udp_for, new_direct_udp_for_unverified},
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
async fn tcp(addr: &str) -> Result<Wire> {
    let mut wire = as_wire(connect_tcp(addr, 5500).await?)?;
    wire.0.codec_mut().set_max_packet_length(65536);
    wire.set_send_timeout(10_000);
    Ok(wire)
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
async fn udp(server: &str) -> Result<(Arc<UdpSocket>, SocketAddr)> {
    if server.parse::<SocketAddr>().is_ok() {
        return new_direct_udp_for_unverified(server).await;
    }
    new_direct_udp_for(server).await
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
fn as_wire(mut s: hbb_common::Stream) -> Result<Wire> {
    match &mut s {
        hbb_common::Stream::Tcp(w) => {
            let addr = w.local_addr();
            Ok(std::mem::replace(w, Wire::from(tokio::io::empty(), addr)))
        }
        _ => bail!("expected framed transport"),
    }
}
async fn pair(c: &Config, id: &str, uuid: String) -> Result<Wire> {
    Uuid::parse_str(&uuid)?;
    let mut s = tcp(&c.relay).await?;
    let args = rv::RequestRelay {
        licence_key: c.key.clone(),
        id: id.into(),
        uuid,
        ..Default::default()
    };
    s.send(&message(R::RequestRelay(args))).await?;
    Ok(s)
}
async fn relay_request(c: &Config, id: &str) -> Result<Wire> {
    let uuid = Uuid::new_v4().to_string();
    let mut s = tcp(&c.server).await?;
    let r = rv::RequestRelay {
        id: id.into(),
        uuid: uuid.clone(),
        relay_server: c.relay.clone(),
        secure: true,
        ..Default::default()
    };
    s.send(&message(R::RequestRelay(r))).await?;
    match signal(&mut s).await? {
        R::RelayResponse(r) if r.refuse_reason.is_empty() => pair(c, id, uuid).await,
        _ => bail!("relay request refused"),
    }
}
async fn direct(
    addr: SocketAddr,
    local: SocketAddr,
    lan: bool,
    udp: Option<Arc<UdpSocket>>,
) -> Result<(Wire, &'static str)> {
    if let Some(u) = udp {
        u.connect(addr).await?;
        let start = tokio::time::Instant::now();
        // The RustDesk offer window is 400 ms. When NAT discovery or the
        // listener starts late, send one fresh hello on the same mapping.
        // Do not retry a handshake, login, or any application bytes.
        let stream = match quic_stream::connect_direct_with_offer(u.clone(), DIRECT).await {
            Err(e) if e.to_string() == "direct QUIC offer not received" => {
                route_trace!("{} QUIC offer timeout, retrying hello", family(addr));
                quic_stream::connect_direct_with_offer(u, DIRECT).await
            }
            result => result,
        };
        route_trace!(
            "{} QUIC connected={} elapsed={}ms",
            family(addr),
            stream.is_ok(),
            start.elapsed().as_millis()
        );
        let stream = stream?;
        return Ok((as_wire(stream)?, "quic"));
    }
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
pub async fn dial(c: &Config, id: &str, route: Route) -> Result<(Wire, Vec<u8>, &'static str)> {
    ensure!(id.len() <= 64 && !id.is_empty(), "bad ID");
    let force = route == Route::Relay;
    let (probe, v6) = if force || route == Route::Tcp {
        (None, None)
    } else {
        let (a, b) = tokio::join!(mapping_v4(c), mapping_v6());
        (a.ok(), b.ok())
    };
    let mut s = tcp(&c.server).await?;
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
    let reverse = if route == Route::Tcp && !local.ip().is_unspecified() {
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
            if let Some(w) = try_v6(v6, &r.socket_addr_v6, local).await {
                return Ok((w, pk, "quic6"));
            }
            ensure!(route == Route::Auto || force, "direct unavailable");
            Ok((pair(c, id, r.uuid).await?, pk, "hbbr"))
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
            if let Some(w) = try_v6(v6, &p.socket_addr_v6, local).await {
                return Ok((w, p.pk.to_vec(), "quic6"));
            }
            if !force && !p.socket_addr.is_empty() {
                let attempt = async {
                    let a = address(&p.socket_addr)?;
                    let u = if p.is_udp {
                        ensure!(a.is_ipv4(), "unexpected UDP family");
                        Some(probe.context("unrequested UDP path")?.socket)
                    } else {
                        None
                    };
                    if let Some(listener) = reverse
                        .filter(|_| !p.is_udp && !p.is_local() && a.is_ipv4() == local.is_ipv4())
                    {
                        // Prefer a queued preflight from the exact reported peer.
                        // An accept error leaves the original dial and deadline intact.
                        return tokio::select! {
                            biased;
                            Ok(w) = accept_reverse(listener, a) => Ok((w, "tcp-punch")),
                            result = direct(a, local, false, None) => result,
                        };
                    }
                    direct(a, local, p.is_local(), u).await
                };
                match attempt.await {
                    Ok((w, path)) => return Ok((w, p.pk.to_vec(), path)),
                    Err(e) if route == Route::Auto => eprintln!("direct failed: {e}; trying hbbr"),
                    Err(e) => return Err(e),
                }
            }
            ensure!(force || route == Route::Auto, "no direct candidate");
            Ok((relay_request(c, id).await?, p.pk.to_vec(), "hbbr"))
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
async fn try_v6(mapping: Option<Mapping>, encoded: &[u8], local: SocketAddr) -> Option<Wire> {
    let socket = mapping?.socket;
    let addr = address(encoded).ok().filter(public_v6)?;
    // Complete one path before starting the next: the host accepts a single wire.
    direct(addr, local, false, Some(socket))
        .await
        .ok()
        .map(|p| p.0)
}

async fn accept_quic(s: Arc<UdpSocket>, peer: SocketAddr) -> Result<Wire> {
    s.connect(peer).await?;
    route_trace!("{} QUIC listening", family(peer));
    let probe = common::probe(hbb_common::rand::random());
    let mut tick = interval(Duration::from_millis(120));
    let mut data = [0; 2048];
    loop {
        tokio::select! {
            _=tick.tick()=>{punch_io(s.send(&probe).await)?;}
            n=s.recv(&mut data)=>{
                let Some(n)=punch_io(n)? else {continue};
                let bytes=&data[..n];
                if let Some(tid)=common::quic_hello_tid(bytes){
                    route_trace!("{} QUIC hello received",family(peer));
                    match quic_stream::accept_direct_after_hello(s,peer,tid,DIRECT).await?{
                        quic_stream::DirectQuicAccept::Quic(q)=>return as_wire(q),
                        _=>bail!("no QUIC initial")
                    }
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
    let mut s = tcp(&c.server).await?;
    let local = s.local_addr();
    s.send(&reply).await?;
    drop(s);
    accept_tcp_punch(local, None).await
}
async fn incoming_primary(c: &Config, event: R, v6: bytes::Bytes) -> Result<Wire> {
    let (mut s, reply, punch_peer) = match event {
        R::RequestRelay(r) => {
            ensure!(
                r.secure && Uuid::parse_str(&r.uuid).is_ok(),
                "invalid relay request"
            );
            let mut s = tcp(&c.server).await?;
            s.send(&message(R::RelayResponse(rv::RelayResponse {
                socket_addr: r.socket_addr,
                version: VERSION.into(),
                ..Default::default()
            })))
            .await?;
            return pair(c, &c.id, r.uuid).await;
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
                let uuid = Uuid::new_v4().to_string();
                let mut s = tcp(&c.server).await?;
                let mut r = rv::RelayResponse {
                    socket_addr: p.socket_addr,
                    socket_addr_v6: v6,
                    uuid: uuid.clone(),
                    relay_server: c.relay.clone(),
                    version: VERSION.into(),
                    ..Default::default()
                };
                r.set_id(c.id.clone());
                s.send(&message(R::RelayResponse(r))).await?;
                return pair(c, &c.id, uuid).await;
            }
            let reply = message(R::PunchHoleSent(rv::PunchHoleSent {
                id: c.id.clone(),
                socket_addr: p.socket_addr,
                socket_addr_v6: v6,
                relay_server: c.relay.clone(),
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
                Ok(hbbs) => tcp(&hbbs.to_string()).await?,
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
            let s = tcp(&c.server).await?;
            let msg = message(R::LocalAddr(rv::LocalAddr {
                id: c.id.clone(),
                version: VERSION.into(),
                socket_addr: f.socket_addr,
                socket_addr_v6: v6,
                local_addr: AddrMangle::encode(s.local_addr()).into(),
                relay_server: c.relay.clone(),
                ..Default::default()
            }));
            (s, msg, None)
        }
        _ => bail!("unexpected event"),
    };
    let addr = s.local_addr();
    s.send(&reply).await?;
    drop(s);
    accept_tcp_punch(addr, punch_peer).await
}
pub async fn listen(
    c: Arc<Config>,
    tx: tokio::sync::mpsc::Sender<(Wire, u64)>,
    ready: Option<Arc<std::sync::atomic::AtomicBool>>,
) -> Result<()> {
    let (socket, addr) = udp(&c.server).await?;
    socket.connect(addr).await?;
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
    let mut buf = [0; 65536];
    let slots = Arc::new(Semaphore::new(24));
    let mut tick = interval(Duration::from_secs(10));
    let mut incoming_tasks = tokio::task::JoinSet::new();
    let mut registered = false;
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
                ensure!(missed<4,"hbbs unreachable");
                socket.send(if registered{&heartbeat}else{&pk}).await?;
                missed+=1;
            }
            n=socket.recv(&mut buf)=>{
                let Ok(m)=Msg::parse_from_bytes(&buf[..n?]) else{continue};
                match m.union{
                    Some(R::RegisterPeerResponse(r))=>{
                        missed=0;
                        if r.request_pk{socket.send(&pk).await?;}
                    }
                    Some(R::RegisterPkResponse(r))=>{
                        ensure!(r.result.enum_value()==Ok(rv::register_pk_response::Result::OK),"hbbs registration refused: {:?}",r.result);
                        missed=0;
                        if !registered {
                            if let Some(flag)=&ready {flag.store(true,std::sync::atomic::Ordering::Release);} else {println!("READY registered");}
                            registered=true;
                            let _ = socket.send(&heartbeat).await;
                        }
                    },
                    Some(r@(R::PunchHole(_)|R::FetchLocalAddr(_)|R::RequestRelay(_)))=>{
                        let policy=permissions(&r);
                        if policy & ((1<<7)|(1<<3)|(1<<6))==0{continue}
                        let Ok(slot)=slots.clone().try_acquire_owned() else {continue};
                        let (c,tx)=(c.clone(),tx.clone());
                        incoming_tasks.spawn(async move{
                            let _slot=slot;
                            match timeout(Duration::from_secs(12),incoming(&c,r)).await{
                                Ok(Ok(w))=>{let _=tx.send((w,policy)).await;}
                                Ok(Err(e))=>eprintln!("incoming: {e}"),
                                _=>eprintln!("incoming timeout")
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
            tokio::join!(server, direct(peer, local, false, Some(client)))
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
                direct(target, local, false, Some(Arc::new(client)))
            )
        })
        .await
        .unwrap();
        result.0.unwrap();
        result.1.unwrap();
    }
}
