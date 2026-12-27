//! Legacy RustDesk TCP port forwarding (single-stream and multiplexed).
use anyhow::{bail, ensure, Result};
use base::message_proto as rd;
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use hbb_common::{protobuf::Message, tcp::FramedStream as Wire};
use std::collections::HashMap;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
    time::{interval, timeout, Duration, Instant},
};
use tokio_util::codec::{BytesCodec, Framed};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_CHANNELS: usize = 256;
const CHANNEL_WINDOW: u32 = 256 * 1024;
const MAX_FRAME: usize = 64 * 1024;

fn normalize_target(pf: &rd::PortForward) -> (String, bool) {
    if pf.host == "RDP" && pf.port == 0 {
        return ("localhost:3389".to_owned(), true);
    }
    let host = if pf.host.is_empty() {
        "localhost"
    } else {
        pf.host.as_str()
    };
    (format!("{host}:{}", pf.port), false)
}

fn unreachable_error(addr: &str, is_rdp: bool) -> String {
    format!(
        "Failed to access remote {}. Please make sure it is reachable/open.",
        if is_rdp { "RDP" } else { addr }
    )
}

fn peer_info_response(multiplex: bool) -> rd::Message {
    let mut response = rd::LoginResponse::new();
    response.set_peer_info(rd::PeerInfo {
        username: crate::api::username(),
        hostname: crate::api::hostname(),
        platform: "Linux".into(),
        version: "1.5.0".into(),
        features: Some(rd::Features {
            port_forward_mux: multiplex,
            ..Default::default()
        })
        .into(),
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_login_response(response);
    msg
}

fn error_response(text: String) -> rd::Message {
    let mut response = rd::LoginResponse::new();
    response.set_error(text);
    let mut msg = rd::Message::new();
    msg.set_login_response(response);
    msg
}

fn opened_msg(channel_id: i32, success: bool, message: &str, window: u32) -> rd::Message {
    let mut frame = rd::PortForwardChannel::new();
    frame.set_opened(rd::PortForwardOpened {
        channel_id,
        success,
        message: message.into(),
        window,
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_port_forward_channel(frame);
    msg
}

fn data_msg(channel_id: i32, data: Bytes) -> rd::Message {
    let mut frame = rd::PortForwardChannel::new();
    frame.set_data(rd::PortForwardData {
        channel_id,
        data,
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_port_forward_channel(frame);
    msg
}

fn close_msg(channel_id: i32) -> rd::Message {
    let mut frame = rd::PortForwardChannel::new();
    frame.set_close(rd::PortForwardClose {
        channel_id,
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_port_forward_channel(frame);
    msg
}

fn window_update_msg(channel_id: i32, add: u32) -> rd::Message {
    let mut frame = rd::PortForwardChannel::new();
    frame.set_window_update(rd::PortForwardWindowUpdate {
        channel_id,
        add,
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_port_forward_channel(frame);
    msg
}

pub async fn serve(mut w: Wire, _host_id: &str, pf: rd::PortForward) -> Result<()> {
    let (addr, is_rdp) = normalize_target(&pf);
    if pf.multiplex {
        return serve_mux(w, addr).await;
    }
    let sock = match timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr)).await {
        Ok(Ok(s)) => s,
        Ok(Err(_)) | Err(_) => {
            let _ = w.send(&error_response(unreachable_error(&addr, is_rdp))).await;
            return Ok(());
        }
    };
    let _ = sock.set_nodelay(true);
    w.send(&peer_info_response(false)).await?;
    w.set_send_timeout(20000);
    w.set_raw();
    let mut forward = Framed::new(sock, BytesCodec::new());
    let mut last = Instant::now();
    let mut tick = interval(Duration::from_secs(10));
    tick.tick().await;
    loop {
        tokio::select! {
            res = forward.next() => {
                let Some(chunk) = res else { return Ok(()); };
                last = Instant::now();
                w.send_bytes(chunk?.into()).await?;
            }
            res = w.next() => {
                let Some(chunk) = res else { return Ok(()); };
                last = Instant::now();
                timeout(SEND_TIMEOUT, forward.send(chunk?)).await??;
            }
            _ = tick.tick() => {
                ensure!(last.elapsed() < Duration::from_secs(300), "port forward idle timeout");
            }
        }
    }
}

async fn serve_mux(mut w: Wire, login_target: String) -> Result<()> {
    w.0.codec_mut().set_max_packet_length(2 * MAX_FRAME);
    w.set_send_timeout(20000);
    w.send(&peer_info_response(true)).await?;
    let (out_tx, mut out_rx) = mpsc::channel::<rd::Message>(256);
    let mut channels: HashMap<i32, mpsc::Sender<Bytes>> = HashMap::new();
    let mut last = Instant::now();
    let mut probe = interval(Duration::from_secs(10));
    probe.tick().await;

    loop {
        tokio::select! {
            Some(msg) = out_rx.recv() => {
                w.send(&msg).await?;
            }
            packet = w.next() => {
                let Some(bytes) = packet else { return Ok(()); };
                let bytes = bytes?;
                if bytes.is_empty() {
                    continue;
                }
                let msg = rd::Message::parse_from_bytes(&bytes)?;
                last = Instant::now();
                match msg.union {
                    Some(rd::message::Union::TestDelay(t)) if t.from_client => {
                        let mut reply = rd::Message::new();
                        reply.set_test_delay(t);
                        w.send(&reply).await?;
                    }
                    Some(rd::message::Union::Misc(m)) if m.has_close_reason() => return Ok(()),
                    Some(rd::message::Union::LoginRequest(_)) => bail!("cannot switch legacy mode"),
                    Some(rd::message::Union::PortForwardChannel(frame)) => {
                        match frame.union {
                            Some(rd::port_forward_channel::Union::Open(open)) => {
                                channels.retain(|_, tx| !tx.is_closed());
                                let id = open.channel_id;
                                if channels.len() >= MAX_CHANNELS || channels.contains_key(&id) {
                                    let _ = out_tx.send(opened_msg(id, false, "Too many port forward channels", 0)).await;
                                    continue;
                                }
                                let pf = rd::PortForward {
                                    host: open.host,
                                    port: open.port,
                                    ..Default::default()
                                };
                                let (addr, is_rdp) = normalize_target(&pf);
                                if addr != login_target {
                                    let _ = out_tx.send(opened_msg(id, false, "Port forward target not authorized", 0)).await;
                                    continue;
                                }
                                let (in_tx, in_rx) = mpsc::channel::<Bytes>(128);
                                channels.insert(id, in_tx);
                                let out = out_tx.clone();
                                tokio::spawn(run_mux_channel(id, addr, is_rdp, in_rx, out));
                            }
                            Some(rd::port_forward_channel::Union::Data(d)) => {
                                if let Some(tx) = channels.get(&d.channel_id) {
                                    if tx.send(d.data).await.is_err() {
                                        channels.remove(&d.channel_id);
                                    }
                                }
                            }
                            Some(rd::port_forward_channel::Union::Close(c)) => {
                                channels.remove(&c.channel_id);
                            }
                            Some(rd::port_forward_channel::Union::WindowUpdate(_)) => {}
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            _ = probe.tick() => {
                ensure!(last.elapsed() < IDLE_TIMEOUT, "idle legacy port forward session");
                let mut msg = rd::Message::new();
                msg.set_test_delay(rd::TestDelay {
                    time: hbb_common::get_time(),
                    ..Default::default()
                });
                w.send(&msg).await?;
            }
        }
    }
}

async fn run_mux_channel(
    id: i32,
    addr: String,
    is_rdp: bool,
    mut in_rx: mpsc::Receiver<Bytes>,
    out_tx: mpsc::Sender<rd::Message>,
) {
    let sock = match timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr)).await {
        Ok(Ok(s)) => s,
        Ok(Err(_)) | Err(_) => {
            let _ = out_tx
                .send(opened_msg(id, false, &unreachable_error(&addr, is_rdp), 0))
                .await;
            return;
        }
    };
    let _ = sock.set_nodelay(true);
    if out_tx
        .send(opened_msg(id, true, "", CHANNEL_WINDOW))
        .await
        .is_err()
    {
        return;
    }
    let (mut reader, mut writer) = sock.into_split();
    let out_for_write = out_tx.clone();
    let write_task = tokio::spawn(async move {
        let mut drained: u32 = 0;
        while let Some(data) = in_rx.recv().await {
            let charge = u32::try_from(data.len()).unwrap_or(u32::MAX).max(64);
            if writer.write_all(&data).await.is_err() {
                break;
            }
            drained = drained.saturating_add(charge);
            if drained >= CHANNEL_WINDOW / 2 {
                if out_for_write.send(window_update_msg(id, drained)).await.is_err() {
                    break;
                }
                drained = 0;
            }
        }
        let _ = writer.shutdown().await;
    });
    let mut buf = vec![0u8; MAX_FRAME];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out_tx
                    .send(data_msg(id, Bytes::copy_from_slice(&buf[..n])))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }
    write_task.abort();
    let _ = out_tx.send(close_msg(id)).await;
}
