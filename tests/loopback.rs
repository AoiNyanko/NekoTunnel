//! Offline integration with real host/client processes. The fixture implements
//! only registration and the two TCP signalling paths, on loopback.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hbb_common::{
    protobuf::Message,
    rendezvous_proto::{self as rv, rendezvous_message::Union as R, RendezvousMessage},
    sodiumoxide::crypto::sign,
    tcp::FramedStream,
    AddrMangle,
};
use nekotunnel::{
    identity::packet,
    network::{dial, Route},
};
use tokio::{
    net::{TcpListener, TcpStream, UdpSocket},
    time::{timeout, Duration},
};

fn msg(body: R) -> RendezvousMessage {
    RendezvousMessage {
        union: Some(body),
        ..Default::default()
    }
}

async fn broker(tcp: TcpListener, udp: UdpSocket, issuer: sign::SecretKey) -> Result<()> {
    let mut buf = [0; 4096];
    let (n, host) = udp.recv_from(&mut buf).await?;
    let registration = RendezvousMessage::parse_from_bytes(&buf[..n])?
        .register_pk()
        .clone();
    ensure!(registration.pk.len() == 32);
    let cert = rv::IdPk {
        id: registration.id.clone(),
        pk: registration.pk,
        ..Default::default()
    };
    let pk = sign::sign(&cert.write_to_bytes()?, &issuer);
    udp.send_to(
        &msg(R::RegisterPkResponse(Default::default())).write_to_bytes()?,
        host,
    )
    .await?;
    let mut punched = false;
    loop {
        let (client, addr) = tokio::select! {
            r=tcp.accept()=>r?,
            r=udp.recv_from(&mut buf)=>{
                let (_,sender)=r?;
                ensure!(sender==host);
                udp.send_to(&msg(R::RegisterPeerResponse(Default::default())).write_to_bytes()?,host).await?;
                continue;
            }
        };
        let mut client = FramedStream::from(client, addr);
        let req = RendezvousMessage::parse_from_bytes(&packet(&mut client).await?)?;
        let request = req.punch_hole_request();
        ensure!(request.id == cert.id && request.udp_port == 0 && !request.force_relay);
        let socket_addr = AddrMangle::encode(addr).into();
        let event = if !punched {
            R::PunchHole(rv::PunchHole {
                socket_addr,
                nat_type: rv::NatType::ASYMMETRIC.into(),
                ..Default::default()
            })
        } else {
            R::FetchLocalAddr(rv::FetchLocalAddr {
                socket_addr,
                ..Default::default()
            })
        };
        udp.send_to(&msg(event).write_to_bytes()?, host).await?;
        let (peer, endpoint) = tcp.accept().await?;
        let mut peer = FramedStream::from(peer, endpoint);
        let reply = RendezvousMessage::parse_from_bytes(&packet(&mut peer).await?)?;
        let mut response = rv::PunchHoleResponse {
            pk: pk.clone().into(),
            ..Default::default()
        };
        match reply.union.context("missing response")? {
            R::PunchHoleSent(p) if !punched && p.id == cert.id => {
                response.socket_addr = AddrMangle::encode(endpoint).into();
                response.set_nat_type(rv::NatType::ASYMMETRIC);
                punched = true;
            }
            R::LocalAddr(l) if punched && l.id == cert.id => {
                response.socket_addr = l.local_addr;
                response.set_is_local(true);
            }
            _ => anyhow::bail!("unexpected response"),
        }
        client.send(&msg(R::PunchHoleResponse(response))).await?;
    }
}

#[tokio::test]
async fn tcp_dial_uses_only_the_announced_reverse_connection() -> Result<()> {
    check_tcp_dial(true).await
}

#[tokio::test]
async fn tcp_dial_still_connects_to_a_listening_host() -> Result<()> {
    check_tcp_dial(false).await
}

async fn check_tcp_dial(reverse: bool) -> Result<()> {
    let broker = TcpListener::bind("127.0.0.1:0").await?;
    let server = broker.local_addr()?;
    let config = serde_json::from_value(serde_json::json!({
        "id": "client", "server": server.to_string(), "relay": "", "key": "",
        "uuid": "", "secret": "", "salt": "", "verifier": "", "services": {}, "grants": {}
    }))?;
    let host = async {
        let (stream, controller) = broker.accept().await?;
        let mut signal = FramedStream::from(stream, server);
        let req = RendezvousMessage::parse_from_bytes(&packet(&mut signal).await?)?;
        ensure!(req.punch_hole_request().id == "host");
        // The broker reports an endpoint only after preflight. The unrelated
        // socket uses the same IP but must never receive application data.
        let _unrelated = TcpStream::connect(controller).await?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let preflight = if reverse {
            Some(TcpStream::connect(controller).await?)
        } else {
            None
        };
        let addr = match &preflight {
            Some(peer) => peer.local_addr()?,
            None => listener.local_addr()?,
        };
        let mut reply = rv::PunchHoleResponse {
            socket_addr: AddrMangle::encode(addr).into(),
            pk: vec![1].into(),
            ..Default::default()
        };
        reply.set_nat_type(rv::NatType::ASYMMETRIC);
        signal.send(&msg(R::PunchHoleResponse(reply))).await?;
        let peer = match preflight {
            Some(peer) => peer,
            None => listener.accept().await?.0,
        };
        let mut wire = FramedStream::from(peer, addr);
        let data = packet(&mut wire).await?;
        wire.send_raw(data).await
    };
    let client = async {
        let (mut wire, _, path) = dial(&config, "host", Route::Tcp).await?;
        ensure!(path == "tcp-punch");
        wire.send_raw(b"echo".to_vec()).await?;
        ensure!(packet(&mut wire).await? == b"echo");
        Ok::<_, anyhow::Error>(())
    };
    timeout(Duration::from_secs(5), async {
        tokio::try_join!(host, client)
    })
    .await??;
    Ok(())
}

#[tokio::test]
#[ignore = "requires Node.js 22+ and local socket access"]
async fn cli_and_sdk() -> Result<()> {
    run("tests/loopback.mjs", &[]).await
}

#[tokio::test]
#[ignore = "requires Node.js 22+ and a real 60-second approval expiry"]
async fn login_modes_and_expiry() -> Result<()> {
    for mode in ["both", "password", "approve"] {
        run("tests/login-policy.mjs", &[mode]).await?;
    }
    Ok(())
}

async fn run(script: &str, args: &[&str]) -> Result<()> {
    hbb_common::sodiumoxide::init().unwrap();
    let (root, issuer) = sign::gen_keypair();
    // A free ephemeral TCP port can lie inside a Windows UDP exclusion range.
    let mut retries = 16;
    let (tcp, udp, addr) = loop {
        let tcp = TcpListener::bind("127.0.0.1:0").await?;
        let addr = tcp.local_addr()?;
        match UdpSocket::bind(addr).await {
            Ok(udp) => break (tcp, udp, addr),
            Err(e)
                if retries > 0
                    && (e.kind() == std::io::ErrorKind::AddrInUse
                        || e.raw_os_error() == Some(10013)) =>
            {
                retries -= 1
            }
            Err(e) => return Err(e.into()),
        }
    };
    let mut driver = tokio::process::Command::new("node")
        .args([script, &addr.to_string(), &B64.encode(root.0)])
        .args(args)
        .env("NEKO_RUNTIME", env!("CARGO_BIN_EXE_nekotunnel"))
        .env_remove("NEKO_PASSWORD")
        .env_remove("NEKO_OTP")
        .kill_on_drop(true)
        .spawn()?;
    tokio::select! {
        r=broker(tcp,udp,issuer)=>r?,
        r=timeout(Duration::from_secs(125),driver.wait())=>ensure!(r??.success(),"Node integration failed: {script} {args:?}"),
    }
    Ok(())
}
