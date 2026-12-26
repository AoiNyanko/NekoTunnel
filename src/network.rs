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
    tcp::{new_listener, FramedStream as Wire},
    AddrMangle,
};
use std::{net::SocketAddr, sync::Arc};
use tokio::{
    net::{lookup_host, UdpSocket},
    sync::Semaphore,
    time::{interval, timeout, Duration},
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(7);
const DIRECT: Duration = Duration::from_secs(3);
const VERSION: &str = "1.5.0";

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
    let server = lookup_host(addr)
        .await?
        .find(SocketAddr::is_ipv4)
        .context("no IPv4 server")?;
    let mut wire = Wire::new(server, None, 5500).await?;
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
async fn udp(server: &str) -> Result<(UdpSocket, SocketAddr)> {
    let a = lookup_host(server)
        .await?
        .find(SocketAddr::is_ipv4)
        .context("no IPv4 rendezvous address")?;
    Ok((UdpSocket::bind("0.0.0.0:0").await?, a))
}
async fn mapping(c: &Config) -> Result<(UdpSocket, i32)> {
    let (s, server) = udp(&c.server).await?;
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
                return Ok((s, port));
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
        _ => bail!("expected framed QUIC"),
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
    udp: Option<UdpSocket>,
) -> Result<(Wire, &'static str)> {
    if let Some(u) = udp {
        u.connect(addr).await?;
        let stream = quic_stream::connect_direct_with_offer(Arc::new(u), DIRECT).await?;
        return Ok((as_wire(stream)?, "quic"));
    }
    let w = Wire::new(addr, if lan { None } else { Some(local) }, 2400).await?;
    Ok((w, if lan { "lan" } else { "tcp-punch" }))
}
pub async fn dial(c: &Config, id: &str, route: Route) -> Result<(Wire, Vec<u8>, &'static str)> {
    ensure!(id.len() <= 64 && !id.is_empty(), "bad ID");
    let force = route == Route::Relay;
    let probe = if force || route == Route::Tcp {
        None
    } else {
        mapping(c).await.ok()
    };
    let mut s = tcp(&c.server).await?;
    let local = s.local_addr();
    let ph = rv::PunchHoleRequest {
        id: id.into(),
        licence_key: c.key.clone(),
        version: VERSION.into(),
        nat_type: rv::NatType::ASYMMETRIC.into(),
        udp_port: probe.as_ref().map(|v| v.1).unwrap_or(0),
        force_relay: force,
        ..Default::default()
    };
    s.send(&message(R::PunchHoleRequest(ph))).await?;
    let reply = signal(&mut s).await?;
    drop(s);
    match reply {
        R::RelayResponse(r) => {
            ensure!(route == Route::Auto || force, "direct unavailable");
            ensure!(
                !r.pk().is_empty() && r.refuse_reason.is_empty(),
                "missing relay identity"
            );
            let pk = r.pk().to_vec();
            Ok((pair(c, id, r.uuid).await?, pk, "hbbr"))
        }
        R::PunchHoleResponse(p) => {
            ensure!(
                !p.pk.is_empty(),
                "no signed peer identity (offline, login required or invalid server key): {:?}",
                p.failure
            );
            if !force && !p.socket_addr.is_empty() {
                let a = address(&p.socket_addr)?;
                let u = if p.is_udp {
                    Some(probe.context("unrequested UDP path")?.0)
                } else {
                    None
                };
                match direct(a, local, p.is_local(), u).await {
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
async fn accept_quic(c: &Config, peer: SocketAddr, reply: Msg) -> Result<Wire> {
    let (s, server) = udp(&c.server).await?;
    s.send_to(&reply.write_to_bytes()?, server).await?;
    s.connect(peer).await?;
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
                    match quic_stream::accept_direct_after_hello(Arc::new(s),peer,tid,DIRECT).await?{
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
async fn incoming(c: &Config, event: R) -> Result<Wire> {
    let (mut s, reply) = match event {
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
            if p.force_relay
                || p.nat_type.enum_value() == Ok(rv::NatType::SYMMETRIC) && p.udp_port == 0
            {
                let uuid = Uuid::new_v4().to_string();
                let mut s = tcp(&c.server).await?;
                let mut r = rv::RelayResponse {
                    socket_addr: p.socket_addr,
                    uuid: uuid.clone(),
                    relay_server: c.relay.clone(),
                    version: VERSION.into(),
                    ..Default::default()
                };
                r.set_id(c.id.clone());
                s.send(&message(R::RelayResponse(r))).await?;
                return pair(c, &c.id, uuid).await;
            }
            let mut addr = address(&p.socket_addr)?;
            let reply = message(R::PunchHoleSent(rv::PunchHoleSent {
                id: c.id.clone(),
                socket_addr: p.socket_addr,
                relay_server: c.relay.clone(),
                version: VERSION.into(),
                nat_type: rv::NatType::ASYMMETRIC.into(),
                ..Default::default()
            }));
            if p.udp_port > 0 {
                addr.set_port(p.udp_port.try_into()?);
                return accept_quic(c, addr, reply).await;
            }
            let s = tcp(&c.server).await?;
            // Open the NAT mapping before hbbs signals the controller.
            let _probe = Wire::new(addr, Some(s.local_addr()), 35).await;
            (s, reply)
        }
        R::FetchLocalAddr(f) => {
            let s = tcp(&c.server).await?;
            let msg = message(R::LocalAddr(rv::LocalAddr {
                id: c.id.clone(),
                version: VERSION.into(),
                socket_addr: f.socket_addr,
                local_addr: AddrMangle::encode(s.local_addr()).into(),
                relay_server: c.relay.clone(),
                ..Default::default()
            }));
            (s, msg)
        }
        _ => bail!("unexpected event"),
    };
    let addr = s.local_addr();
    let listener = new_listener(addr, true).await?;
    s.send(&reply).await?;
    drop(s);
    let (t, _) = listener.accept().await?;
    t.set_nodelay(true)?;
    Ok(Wire::from(t, addr))
}
pub async fn listen(c: Arc<Config>, tx: tokio::sync::mpsc::Sender<(Wire, u64)>) -> Result<()> {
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
    let mut registered = false;
    let mut missed = 0;
    loop {
        tokio::select! {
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
                        if !registered {println!("READY registered"); registered=true;}
                    },
                    Some(r@(R::PunchHole(_)|R::FetchLocalAddr(_)|R::RequestRelay(_)))=>{
                        let policy=permissions(&r);
                        if policy & ((1<<7)|(1<<3)|(1<<6))==0{continue}
                        let Ok(slot)=slots.clone().try_acquire_owned() else {continue};
                        let (c,tx)=(c.clone(),tx.clone());
                        tokio::spawn(async move{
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
