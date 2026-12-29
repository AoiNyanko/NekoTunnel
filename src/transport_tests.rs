// Included in network::tests so the scenarios exercise the actual brokers,
// handshakes and framed IO rather than private copies of the path selection.
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// No common local relay address: the Host must return HBBS's logical
// candidate and the controller must apply its own WS override to that node.
#[tokio::test]
async fn traditional_hbbs_with_mixed_tcp_and_ws_relay() -> Result<()> {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response},
        Message as WsMessage,
    };
    let (mut h, mut c, signed) = identity::tests::fixture();
    let hbbs = TcpListener::bind("127.0.0.1:0").await?;
    let raw = TcpListener::bind("127.0.0.1:0").await?;
    let ws = TcpListener::bind("127.0.0.1:0").await?;
    let node = raw.local_addr()?.to_string();
    for (cfg, protocol, url) in [
        (&mut h, "tcp", String::new()),
        (&mut c, "ws", format!("ws://{}/edge", ws.local_addr()?)),
    ] {
        cfg.import_server(
            &serde_json::json!({
                "host":hbbs.local_addr()?.to_string(), "key":cfg.key,
                "relay_rules":[{"relay":node,"protocol":protocol,"url":url}]
            })
            .to_string(),
        )?;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let broker = async {
        let (s, from) = hbbs.accept().await?;
        let mut control = Wire::from(s, from);
        let R::PunchHoleRequest(p) = signal(&mut control).await? else {
            bail!("expected request")
        };
        assert!(p.force_relay);
        tx.send(R::PunchHole(rv::PunchHole {
            socket_addr: AddrMangle::encode(from).into(),
            relay_server: node.clone(),
            force_relay: true,
            ..Default::default()
        }))
        .unwrap();
        let (s, from) = hbbs.accept().await?;
        let R::RelayResponse(mut reply) = signal(&mut Wire::from(s, from)).await? else {
            bail!("expected offer")
        };
        assert_eq!(reply.relay_server, node);
        reply.set_pk(signed.into());
        control.send(&message(R::RelayResponse(reply))).await?;
        Ok::<_, anyhow::Error>(())
    };
    let relay = async {
        let (s, from) = raw.accept().await?;
        let mut leg = Wire::from(s, from);
        let R::RequestRelay(req) = signal(&mut leg).await? else {
            bail!("expected first leg")
        };
        let (s, _) = ws.accept().await?;
        let mut web = tokio_tungstenite::accept_hdr_async(s, |req: &Request, resp: Response| {
            assert_eq!(req.uri().path(), "/edge");
            Ok(resp)
        })
        .await?;
        let start = web.next().await.context("missing WS hello")??.into_data();
        let req2 = Msg::parse_from_bytes(&start)?.take_request_relay();
        assert_eq!(req.uuid, req2.uuid);
        assert_eq!(req.licence_key, req2.licence_key);
        loop {
            tokio::select! {
                Some(Ok(buf)) = leg.next() => web.send(WsMessage::Binary(buf.freeze())).await?,
                Some(Ok(WsMessage::Binary(buf))) = web.next() => leg.send_bytes(buf).await?,
                else => break,
            }
        }
        Ok::<_, anyhow::Error>(())
    };
    let clients = async {
        let (_, host, (client, cert, path, chosen)) = tokio::try_join!(
            broker,
            async { incoming(&h, rx.await?).await },
            dial_with_relay(&c, &h.id, Route::Relay)
        )?;
        assert_eq!(chosen, node);
        assert_eq!(path, "ws");
        round_trip(host, client, h.clone(), c.clone(), cert).await
    };
    timeout(Duration::from_secs(10), async {
        tokio::select! {
            result = clients => result,
            result = relay => {result?; bail!("premature relay closure")},
        }
    })
    .await?
}

async fn round_trip(
    mut host: Wire,
    mut client: Wire,
    h: Config,
    c: Config,
    cert: Vec<u8>,
) -> Result<()> {
    let attempts = identity::Attempts::default();
    let (accepted, login) = tokio::join!(
        identity::accept(&mut host, &h, &attempts, u64::MAX),
        identity::dial(
            &mut client,
            &c,
            &h.id,
            &cert,
            "test-only-host-password",
            None,
            false
        )
    );
    login?;
    ensure!(
        matches!(accepted?, identity::Access::Named(_)),
        "login failed"
    );
    let mut a = crate::mux::encrypted(host)?;
    let mut b = crate::mux::encrypted(client)?;
    let data = vec![0x5a; 131073];
    let mut read = vec![0; data.len()];
    tokio::try_join!(a.write_all(&data), b.read_exact(&mut read))?;
    assert_eq!(read, data);
    b.write_all(b"done").await?;
    let mut ack = [0; 4];
    a.read_exact(&mut ack).await?;
    assert_eq!(ack, *b"done");
    Ok(())
}

async fn direct_through_hbbs(protocol: &str) -> Result<()> {
    let (mut h, mut c, signed) = identity::tests::fixture();
    let hbbs = TcpListener::bind("127.0.0.1:0").await?;
    let addr = hbbs.local_addr()?;
    h.server = addr.to_string();
    c.server = h.server.clone();
    c.protocol = protocol.into();
    let (send, recv) = tokio::sync::oneshot::channel();
    let rendezvous = async {
        let (tcp, from) = hbbs.accept().await?;
        let mut control = Wire::from(tcp, addr);
        let R::PunchHoleRequest(ph) = signal(&mut control).await? else {
            bail!("missing request")
        };
        let event = if protocol == "webrtc" {
            ensure!(
                ph.webrtc_sdp_offer.starts_with("webrtc://"),
                "missing offer"
            );
            R::PunchHole(rv::PunchHole {
                socket_addr: AddrMangle::encode(from).into(),
                webrtc_sdp_offer: ph.webrtc_sdp_offer,
                ..Default::default()
            })
        } else {
            R::FetchLocalAddr(rv::FetchLocalAddr {
                socket_addr: AddrMangle::encode(from).into(),
                ..Default::default()
            })
        };
        send.send(event).unwrap();
        let (tcp, from) = hbbs.accept().await?;
        let mut response = Wire::from(tcp, addr);
        let mut answer = rv::PunchHoleResponse {
            pk: signed.into(),
            ..Default::default()
        };
        match signal(&mut response).await? {
            R::LocalAddr(addr) => {
                answer.socket_addr = addr.local_addr;
                answer.set_is_local(true);
            }
            R::PunchHoleSent(p) => {
                answer.socket_addr = AddrMangle::encode(from).into();
                answer.webrtc_sdp_answer = p.webrtc_sdp_answer;
            }
            _ => bail!("unexpected answer"),
        }
        control.send(&message(R::PunchHoleResponse(answer))).await?;
        Ok::<_, anyhow::Error>(())
    };
    let accepting = async { incoming(&h, recv.await?).await };
    let (_, host, (client, cert, path)) =
        tokio::try_join!(rendezvous, accepting, dial(&c, &h.id, Route::Direct))?;
    assert_eq!(if protocol == "tcp" { "lan" } else { protocol }, path);
    round_trip(host, client, h, c, cert).await
}

#[tokio::test]
async fn lan_tcp_address_reuse() -> Result<()> {
    timeout(Duration::from_secs(8), direct_through_hbbs("tcp")).await?
}
#[tokio::test]
async fn forced_routes_do_not_downgrade() -> Result<()> {
    let (mut c, _, _) = identity::tests::fixture();
    c.protocol = "wss".into();
    c.wss = "wss://example.invalid".into();
    assert!(dial(&c, "123456", Route::Direct).await.is_err());
    for protocol in ["quic", "webrtc", "kcp"] {
        c.protocol = protocol.into();
        assert!(dial(&c, "123456", Route::Relay).await.is_err());
        assert!(dial(&c, "123456", Route::Tcp).await.is_err());
    }
    Ok(())
}
#[tokio::test]
async fn lan_kcp_full_duplex() -> Result<()> {
    timeout(Duration::from_secs(12), direct_through_hbbs("kcp")).await?
}
#[tokio::test]
async fn webrtc_gathered_sdp_full_duplex() -> Result<()> {
    timeout(Duration::from_secs(16), direct_through_hbbs("webrtc")).await?
}
#[tokio::test]
async fn v6_preference_allows_v4_only_hbbs() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("localhost:{}", listener.local_addr()?.port());
    assert!(transport::first_tcp(&address, "ipv6")
        .await?
        .local_addr()?
        .is_ipv4());
    Ok(())
}

#[tokio::test]
async fn secure_websocket_paths_and_trust() -> Result<()> {
    use futures::{SinkExt, StreamExt};
    use rustls::{crypto::ring::default_provider, RootCertStore};
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response},
        Message as WsMessage,
    };
    let (mut h, c, cert) = identity::tests::fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    h.wss = format!("wss://{}", listener.local_addr()?);
    h.protocol = "wss".into();
    let rcgen::CertifiedKey {
        cert: leaf,
        key_pair,
    } = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key_pair.serialize_der()).into(),
        )?;
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let mut store = RootCertStore::empty();
    store.add(leaf.der().clone())?;
    let trust = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(store)
            .with_no_client_auth(),
    );
    let reject = async {
        let (tcp, _) = listener.accept().await?;
        assert!(acceptor.accept(tcp).await.is_err());
        Ok::<_, anyhow::Error>(())
    };
    let (untrusted, result) = tokio::join!(transport::gateway(&h, false), reject);
    assert!(untrusted.is_err());
    result?;
    let (listener, acceptor) = (&listener, &acceptor);
    let accept = |expected: &'static str| async move {
        let (tcp, _) = listener.accept().await?;
        let tls = acceptor.accept(tcp).await?;
        let ws = tokio_tungstenite::accept_hdr_async(tls, move |req: &Request, resp: Response| {
            assert_eq!(req.uri().path(), expected);
            Ok(resp)
        })
        .await?;
        Ok::<_, anyhow::Error>(ws)
    };
    let server = async {
        let mut ws = accept("/ws/id").await?;
        let frame = ws.next().await.context("closed")??.into_data();
        assert!(Msg::parse_from_bytes(&frame)?.has_register_pk());
        let reply = message(R::RegisterPkResponse(Default::default())).write_to_bytes()?;
        ws.send(WsMessage::Binary(reply.into())).await?;
        ws.send(WsMessage::Binary(Default::default())).await?;
        assert_eq!(
            ws.next().await.context("closed")??,
            WsMessage::Binary(Default::default())
        );
        let a = accept("/ws/relay").await?;
        let b = accept("/ws/relay").await?;
        let (mut feed_a, mut stream_a) = a.split();
        let (mut feed_b, mut stream_b) = b.split();
        tokio::select! {
            _=async{while let Some(Ok(m))=stream_a.next().await{if feed_b.send(m).await.is_err(){break}}}=>{},
            _=async{while let Some(Ok(m))=stream_b.next().await{if feed_a.send(m).await.is_err(){break}}}=>{}
        }
        Ok::<_, anyhow::Error>(())
    };
    let peers = async {
        let mut broker = Broker::Wss(transport::gateway_with_tls(&h, false, trust.clone()).await?);
        let mut buf = vec![0; 65536];
        let pk = message(R::RegisterPk(Default::default())).write_to_bytes()?;
        register(&mut broker, &pk, &mut buf).await?;
        assert_eq!(broker.recv(&mut buf).await?, 0);
        broker.send(&[]).await?;
        let a = transport::gateway_with_tls(&h, true, trust.clone()).await?;
        let b = transport::gateway_with_tls(&h, true, trust).await?;
        round_trip(a, b, h.clone(), c, cert).await
    };
    timeout(Duration::from_secs(12), async {
        tokio::try_join!(server, peers)
    })
    .await??;
    Ok(())
}
