//! Optional, inbound-only RustDesk compatibility. No desktop capabilities,
//! arbitrary forwarding, application services or authorization by local click.
use crate::identity::Config;
use anyhow::Result;
use base::message_proto as rd;
use hbb_common::tcp::FramedStream as Wire;
use std::sync::Arc;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod port_forward;
#[cfg(target_os = "linux")]
mod terminal;

#[cfg(not(target_os = "linux"))]
pub async fn serve(_: Wire, _: Arc<Config>, _: rd::LoginRequest) -> Result<()> {
    anyhow::bail!("legacy services require Linux")
}

#[cfg(target_os = "linux")]
pub async fn serve(mut w: Wire, c: Arc<Config>, lr: rd::LoginRequest) -> Result<()> {
    use anyhow::{ensure, Context};
    use hbb_common::protobuf::Message;
    use tokio::time::{interval, Duration, Instant};
    if lr.has_port_forward() {
        ensure!(c.legacy_port_forward, "legacy port forward disabled");
        return port_forward::serve(w, &c.id, lr.port_forward().clone()).await;
    }
    let mut files = if lr.has_file_transfer() {
        Some(files::Share::new(
            c.legacy_files.as_ref().context("no share")?,
        )?)
    } else {
        None
    };
    let tty = lr.has_terminal() && c.legacy_terminal;
    ensure!(files.is_some() || tty, "legacy permission denied");
    let mut response = rd::LoginResponse::new();
    response.set_peer_info(rd::PeerInfo {
        username: crate::api::username(),
        hostname: crate::api::hostname(),
        platform: "Linux".into(),
        version: "1.5.0".into(),
        features: Some(rd::Features {
            terminal: tty,
            ..Default::default()
        })
        .into(),
        ..Default::default()
    });
    let mut msg = rd::Message::new();
    msg.set_login_response(response);
    w.send(&msg).await?;
    w.0.codec_mut().set_max_packet_length(1024 * 1024);
    w.set_send_timeout(20000);
    if let Some(share) = &mut files {
        let req = lr.file_transfer();
        let first = share
            .list(&req.dir, req.show_hidden)
            .or_else(|_| share.list("/", false))?;
        w.send(&first).await?;
    }
    let mut terminal = terminal::Session::default();
    let mut last = Instant::now();
    let mut probe = interval(Duration::from_secs(10));
    probe.tick().await;
    loop {
        let outbound = tokio::select! {
            packet=w.next()=>{
                let Some(bytes)=packet else {return Ok(())};
                let bytes=bytes?;
                if bytes.is_empty(){continue}
                let msg=rd::Message::parse_from_bytes(&bytes)?;
                last=Instant::now();
                match msg.union{
                    Some(rd::message::Union::TestDelay(t)) if t.from_client=>{
                        let mut msg=rd::Message::new();msg.set_test_delay(t);Some(msg)
                    }
                    Some(rd::message::Union::TerminalAction(a)) if tty=>terminal.input(a).await?,
                    Some(rd::message::Union::Misc(m)) if m.has_close_reason()=>return Ok(()),
                    Some(rd::message::Union::FileAction(a)) if files.is_some()=>files.as_mut().unwrap().action(a),
                    Some(rd::message::Union::FileResponse(r)) if files.is_some()=>files.as_mut().unwrap().receive(r),
                    Some(rd::message::Union::LoginRequest(_))=>anyhow::bail!("cannot switch legacy mode"),
                    _=>None,
                }
            }
            result=terminal.output(),if tty=>Some(result?),
            _=tokio::task::yield_now(),if files.as_ref().is_some_and(|f|f.sending())=>files.as_mut().unwrap().next(),
            _=probe.tick()=>{
                ensure!(last.elapsed().as_secs()<60,"idle legacy session");
                let mut msg=rd::Message::new();
                msg.set_test_delay(rd::TestDelay{time:hbb_common::get_time(),..Default::default()});
                Some(msg)
            }
        };
        if let Some(msg) = outbound {
            w.send(&msg).await?
        }
    }
}
