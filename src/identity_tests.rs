use super::*;
use tokio::time::timeout;

const PASSWORD: &str = "test-only-host-password";
pub(crate) fn fixture() -> (Config, Config, Vec<u8>) {
    hbb_common::sodiumoxide::init().unwrap();
    let (root, issuer) = sign::gen_keypair();
    let config = |id: &str| {
        let (_, secret) = sign::gen_keypair();
        Config {
            id: id.into(),
            server: "unused".into(),
            relay: "unused".into(),
            relay_options: Default::default(),
            api_server: None,
            ip_family: String::new(),
            protocol: String::new(),
            wss: String::new(),
            key: B64.encode(root.0),
            uuid: uuid::Uuid::new_v4().to_string(),
            secret: B64.encode(secret.0),
            salt: "test-salt".into(),
            verifier: B64.encode(h1(PASSWORD, "test-salt")),
            totp: None,
            services: BTreeMap::from([("echo".into(), "builtin:echo".into())]),
            grants: BTreeMap::new(),
            allowlist: Allowlist::default(),
            legacy_files: None,
            legacy_terminal: false,
            legacy_port_forward: false,
            auth_mode: Default::default(),
        }
    };
    let mut server = config("123456789");
    let client = config("987654321");
    server
        .grants
        .insert(B64.encode(client.pk().unwrap().0), vec!["echo".into()]);
    let cert = IdPk {
        id: server.id.clone(),
        pk: server.pk().unwrap().0.to_vec().into(),
        ..Default::default()
    };
    let signed = sign::sign(&cert.write_to_bytes().unwrap(), &issuer);
    (server, client, signed)
}
fn pair() -> (Wire, Wire) {
    let (a, b) = tokio::io::duplex(256 * 1024);
    let addr = "127.0.0.1:10000".parse().unwrap();
    (Wire::from(a, addr), Wire::from(b, addr))
}
async fn login(
    s: Config,
    c: Config,
    cert: Vec<u8>,
    policy: u64,
    pass: &str,
    otp: Option<String>,
) -> bool {
    let (mut a, mut b) = pair();
    let id = s.id.clone();
    let task = tokio::spawn(async move { accept(&mut a, &s, &Attempts::default(), policy).await });
    let result = dial(&mut b, &c, &id, &cert, pass, otp, false).await;
    drop(b);
    let accepted = matches!(task.await.unwrap(), Ok(Access::Named(_)));
    if pass == "wrong" {
        assert!(result
            .as_ref()
            .is_err_and(|err| err.is::<PasswordRejected>()));
    }
    assert_eq!(result.is_ok(), accepted);
    accepted
}
#[tokio::test]
async fn requires_both_identities_login_and_policy() {
    for i in 0..7 {
        let (mut s, mut c, mut cert) = fixture();
        let mut pass = PASSWORD;
        let mut policy = u64::MAX;
        match i {
            1 => cert[0] ^= 1,
            2 => s.id = "110000000".into(),
            3 => s.grants.clear(),
            4 => pass = "wrong",
            5 => policy = 1 << 3,
            6 => c.key = B64.encode(sign::gen_keypair().0 .0),
            _ => {}
        }
        assert_eq!(
            login(s, c, cert, policy, pass, None).await,
            i == 0,
            "case {i}"
        );
    }
}
#[tokio::test]
async fn second_factor_when_enabled() {
    use totp_rs::{Algorithm, Secret, TOTP};
    let secret = Secret::generate_secret();
    let code = TOTP::new(Algorithm::SHA1, 6, 1, 30, secret.to_bytes().unwrap())
        .unwrap()
        .generate_current()
        .unwrap();
    for otp in [None, Some("bad".into()), Some(code.clone())] {
        let (mut s, c, cert) = fixture();
        s.totp = Some(secret.to_encoded().to_string());
        let wanted = otp.as_ref() == Some(&code);
        assert_eq!(login(s, c, cert, u64::MAX, PASSWORD, otp).await, wanted)
    }
}
#[test]
fn service_names_are_not_endpoints() {
    for name in ["", "a\nb", "127.0.0.1:22", "/tmp/x", "\\pipe", "a b"] {
        assert!(!valid_service(name))
    }
    assert!(valid_service("editor.acp-v1"));
    let attempts = Attempts::default();
    for _ in 0..12 {
        attempts.check().unwrap()
    }
    assert!(attempts.check().is_err());
}
async fn receive(w: &mut Wire) -> Result<rd::Message> {
    Ok(rd::Message::parse_from_bytes(
        &timeout(Duration::from_secs(3), packet(w)).await??,
    )?)
}
// Use the stock SignedId / PublicKey / Hash / LoginRequest wire messages,
// with no Neko extension and an initial empty password dialog.
async fn classic(s: Config, mut lr: rd::LoginRequest, policy: u64) -> Result<Wire> {
    let (mut a, mut b) = pair();
    let pk = s.pk()?;
    let id = s.id.clone();
    tokio::spawn(async move {
        if let Ok(Access::Legacy(l, _lease)) =
            accept(&mut a, &s, &Attempts::default(), policy).await
        {
            let _ = crate::legacy::serve(a, Arc::new(s), *l).await;
        }
    });
    let hello = receive(&mut b).await?;
    let target = identify(&hello.signed_id().id, &pk, &id)?;
    let (ephemeral, sk) = box_::gen_keypair();
    let k = secretbox::gen_key();
    let sealed = box_::seal(
        &k.0,
        &box_::Nonce([0; 24]),
        &box_::PublicKey::from_slice(&target.pk).unwrap(),
        &sk,
    );
    let mut msg = rd::Message::new();
    msg.set_public_key(rd::PublicKey {
        asymmetric_value: ephemeral.0.to_vec().into(),
        symmetric_value: sealed.into(),
        kx_version: 1,
        ..Default::default()
    });
    b.send(&msg).await?;
    b.set_key_split(
        k,
        true,
        &KxTranscript {
            initiator_pk: &ephemeral.0,
            responder_pk: &target.pk,
            advertised: target.kx_version,
            picked: 1,
        },
    )?;
    let hash = receive(&mut b).await?.take_hash();
    lr.username = id;
    lr.version = "1.5.0".into();
    msg.set_login_request(lr.clone());
    b.send(&msg).await?;
    ensure!(
        receive(&mut b).await?.login_response().error() == "Empty Password",
        "mode not available"
    );
    lr.password = proof(&h1(PASSWORD, &hash.salt), &hash.challenge)
        .to_vec()
        .into();
    msg.set_login_request(lr);
    b.send(&msg).await?;
    ensure!(
        receive(&mut b).await?.login_response().has_peer_info(),
        "expected peer info"
    );
    Ok(b)
}
#[test]
fn plugin_legacy_policy_keeps_stricter_authentication() {
    let (mut host, _, _) = fixture();
    let original = host.clone();
    assert_eq!(
        host.set_legacy(None, true, false).is_ok(),
        cfg!(target_os = "linux")
    );
    host = original;
    host.totp = Some("enabled".into());
    assert!(host.set_legacy(None, true, false).is_err());
    assert!(host.totp.is_some());
    host.totp = None;
    host.auth_mode = crate::approval::AuthMode::Approve;
    assert!(host.set_legacy(None, false, true).is_err());
    host.auth_mode = crate::approval::AuthMode::Both;
    host.allowlist.enabled = true;
    host.allowlist
        .ids
        .insert("12345678".into(), Some("pinned".into()));
    assert!(host.set_legacy(None, true, true).is_err());
    assert!(!host.allowlist.permits("12345678", None));
    assert!(!host.legacy_terminal && !host.legacy_port_forward && host.legacy_files.is_none());
}

#[tokio::test]
async fn legacy_is_opt_in_and_never_desktop_or_forward() {
    for i in 0..4 {
        let (mut s, _, _) = fixture();
        s.legacy_terminal = i > 0;
        let mut req = rd::LoginRequest::new();
        if i == 0 || i == 3 {
            req.set_terminal(Default::default())
        }
        if i == 2 {
            req.set_port_forward(Default::default())
        }
        assert!(classic(s, req, if i == 3 { 1 << 7 } else { u64::MAX })
            .await
            .is_err());
    }
}
#[cfg(target_os = "linux")]
#[tokio::test]
async fn classic_terminal_round_trip() -> Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        return Ok(());
    }
    let (mut s, _, _) = fixture();
    s.legacy_terminal = true;
    let mut req = rd::LoginRequest::new();
    req.set_terminal(Default::default());
    let mut b = classic(s, req, 1 << 6).await?;
    let mut msg = rd::Message::new();
    let mut a = rd::TerminalAction::new();
    a.set_open(rd::OpenTerminal {
        cols: 80,
        rows: 22,
        ..Default::default()
    });
    msg.set_terminal_action(a);
    b.send(&msg).await?;
    ensure!(
        receive(&mut b).await?.terminal_response().opened().success,
        "PTY did not open"
    );
    let mut a = rd::TerminalAction::new();
    a.set_data(rd::TerminalData {
        data: b"printf 'verified-%s\\n' pty-test\r".to_vec().into(),
        ..Default::default()
    });
    msg.set_terminal_action(a);
    b.send(&msg).await?;
    let mut output = Vec::new();
    for _ in 0..24 {
        output.extend_from_slice(&receive(&mut b).await?.terminal_response().data().data);
        if String::from_utf8_lossy(&output).contains("verified-pty-test") {
            return Ok(());
        }
    }
    bail!("terminal output not received")
}
#[cfg(target_os = "linux")]
#[tokio::test]
async fn classic_file_download_upload_and_confinement() -> Result<()> {
    use base::fs as file;
    let (mut s, _, _) = fixture();
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root)?;
    fs::write(root.join("sample"), b"abc")?;
    std::os::unix::fs::symlink("/", &root.join("link"))?;
    s.legacy_files = Some(root.clone());
    let mut req = rd::LoginRequest::new();
    req.set_file_transfer(Default::default());
    let mut b = classic(s, req, 1 << 3).await?;
    assert_eq!(
        receive(&mut b).await?.file_response().dir().entries.len(),
        1
    );
    for path in ["/../test", "/link/etc/hosts"] {
        b.send(&file::new_send(
            1,
            file::JobType::Generic,
            path.into(),
            0,
            false,
        ))
        .await?;
        assert!(receive(&mut b).await?.file_response().has_error());
    }
    b.send(&file::new_send(
        1,
        file::JobType::Generic,
        "/sample".into(),
        0,
        false,
    ))
    .await?;
    assert!(receive(&mut b).await?.file_response().has_dir());
    let digest = receive(&mut b).await?.take_file_response().take_digest();
    assert_eq!(digest.file_size, 3);
    let mut conf = rd::FileTransferSendConfirmRequest {
        id: 1,
        ..Default::default()
    };
    conf.set_offset_blk(0);
    b.send(&file::new_send_confirm(conf)).await?;
    let mut block = receive(&mut b).await?.take_file_response().take_block();
    assert_eq!(&block.data[..], b"abc");
    assert!(receive(&mut b)
        .await?
        .file_response()
        .block()
        .data
        .is_empty());
    assert!(receive(&mut b).await?.file_response().has_done());
    b.send(&file::new_receive(
        1,
        "/upload".into(),
        0,
        vec![rd::FileEntry {
            size: 3,
            entry_type: rd::FileType::File.into(),
            ..Default::default()
        }],
        3,
    ))
    .await?;
    let mut msg = rd::Message::new();
    let mut r = rd::FileResponse::new();
    r.set_digest(digest);
    msg.set_file_response(r);
    b.send(&msg).await?;
    assert!(receive(&mut b).await?.file_action().has_send_confirm());
    b.send(&file::new_block(block.clone())).await?;
    block.data = Default::default();
    b.send(&file::new_block(block)).await?;
    b.send(&file::new_done(1, 1)).await?;
    assert!(receive(&mut b).await?.file_response().has_done());
    assert_eq!(fs::read(root.join("upload"))?, b"abc");
    fs::remove_dir_all(root)?;
    Ok(())
}
#[cfg(target_os = "linux")]
#[tokio::test]
async fn classic_port_forward_round_trip() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port() as i32;
    let echo = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut s, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 64];
                if let Ok(n) = s.read(&mut buf).await {
                    let _ = s.write_all(&buf[..n]).await;
                }
            });
        }
    });
    // 1. Raw single-stream port forward
    let (mut s, _, _) = fixture();
    s.legacy_port_forward = true;
    let mut req = rd::LoginRequest::new();
    req.set_port_forward(rd::PortForward {
        host: "127.0.0.1".into(),
        port,
        multiplex: false,
        ..Default::default()
    });
    let mut b = classic(s.clone(), req, 1 << 7).await?;
    b.set_raw();
    b.send_bytes(bytes::Bytes::from_static(b"ping-raw")).await?;
    let got = timeout(Duration::from_secs(3), b.next()).await?.unwrap()?;
    assert_eq!(&got[..], b"ping-raw");
    drop(b);

    // 2. Multiplexed port forward
    let mut req = rd::LoginRequest::new();
    req.set_port_forward(rd::PortForward {
        host: "127.0.0.1".into(),
        port,
        multiplex: true,
        ..Default::default()
    });
    let mut b = classic(s, req, 1 << 7).await?;
    let mut open = rd::PortForwardChannel::new();
    open.set_open(rd::PortForwardOpen {
        channel_id: 1,
        host: "127.0.0.1".into(),
        port,
        window: 65536,
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_port_forward_channel(open);
    b.send(&msg).await?;
    assert!(
        receive(&mut b)
            .await?
            .port_forward_channel()
            .opened()
            .success
    );
    let mut data = rd::PortForwardChannel::new();
    data.set_data(rd::PortForwardData {
        channel_id: 1,
        data: bytes::Bytes::from_static(b"ping-mux"),
        ..Default::default()
    });
    msg.set_port_forward_channel(data);
    b.send(&msg).await?;
    assert_eq!(
        &receive(&mut b).await?.port_forward_channel().data().data[..],
        b"ping-mux"
    );
    drop(b);
    let _ = timeout(Duration::from_secs(3), echo).await;
    Ok(())
}
#[tokio::test]
async fn wildcard_id_filter_pin_and_password_rotation() {
    let (mut host, c, cert) = fixture();
    host.grants = BTreeMap::from([("*".into(), vec!["echo".into()])]);
    let check = |s: Config, p: &'static str| login(s, c.clone(), cert.clone(), u64::MAX, p, None);
    assert!(check(host.clone(), PASSWORD).await);
    assert!(!check(host.clone(), "wrong password").await);
    host.allowlist.enabled = true;
    assert!(host.validate().is_err());
    host.allowlist.ids.insert("123123123".into(), None);
    assert!(!check(host.clone(), PASSWORD).await);
    host.allowlist.ids.insert(c.id.clone(), None);
    assert!(check(host.clone(), PASSWORD).await);
    let key = B64.encode(c.pk().unwrap().0);
    host.allowlist
        .ids
        .insert(c.id.clone(), Some(B64.encode(host.pk().unwrap().0)));
    assert!(!check(host.clone(), PASSWORD).await);
    host.allowlist.ids.insert(c.id.clone(), Some(key.clone()));
    assert!(!host.allowlist.permits(&c.id, None));
    assert!(check(host.clone(), PASSWORD).await);
    host.set_password("new test password").unwrap();
    assert!(!check(host.clone(), PASSWORD).await);
    assert!(check(host.clone(), "new test password").await);
    host.grants.insert(key, vec![]);
    assert!(!check(host, "new test password").await);
}
