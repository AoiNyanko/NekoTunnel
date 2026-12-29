use crate::log_locale::Message as L;
use crate::{
    approval::{ApprovalHub, Controller, ADMIN_SERVICE},
    identity::{valid_service, Config},
    ipc,
};
use anyhow::{bail, ensure, Context, Result};
use futures::{future::poll_fn, SinkExt, StreamExt};
use hbb_common::tcp::FramedStream;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    task::Poll,
};
use tokio::{
    io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream},
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::{timeout, Duration},
};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Connection, Mode};

pub type Channel = Compat<yamux::Stream>;
#[derive(Clone)]
pub struct Dialer {
    tx: mpsc::Sender<oneshot::Sender<Channel>>,
    ended_by_host: Arc<AtomicBool>,
}
impl Dialer {
    pub async fn closed(&self) -> bool {
        self.tx.closed().await;
        self.ended_by_host.load(Ordering::Acquire)
    }
}
const DEADLINE: Duration = Duration::from_secs(8);
type Session = Connection<Compat<DuplexStream>>;

pub fn encrypted(mut w: FramedStream) -> Result<DuplexStream> {
    w.0.codec_mut().set_max_packet_length(65536 + 16);
    let (mut sink, mut source) = w.0.split();
    let mut tx = w.2.take().context("unauthenticated stream")?;
    let mut rx = tx.clone();
    // Independent pumps keep inbound window updates moving when the writer stalls.
    let (user, pump) = io::duplex(256 * 1024);
    let (mut read, mut write) = io::split(pump);
    tokio::spawn(async move {
        let upload = async {
            let mut b = vec![0; 65536];
            loop {
                // A tag-only *authenticated* record keeps inactive routes alive.
                // No control data or synthesized bytes reach the application.
                let n = match timeout(Duration::from_secs(12), read.read(&mut b)).await {
                    Ok(Ok(0)) => break,
                    Ok(result) => result?,
                    Err(_) => 0,
                };
                timeout(Duration::from_secs(30), sink.send(tx.enc(&b[..n]).into())).await??;
            }
            sink.close().await?;
            Ok::<_, anyhow::Error>(())
        };
        let download = async {
            while let Some(item) = timeout(Duration::from_secs(45), source.next())
                .await
                .context("peer heartbeat expired")?
            {
                let mut b = item?;
                ensure!(b.len() >= 16, "invalid encrypted frame");
                rx.dec(&mut b)?;
                if !b.is_empty() {
                    write.write_all(&b).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        if let Err(e) = tokio::select! {v=upload=>v, v=download=>v} {
            crate::diagnostics::stream_error!(L::Encrypted, e)
        }
    });
    Ok(user)
}
fn start(w: FramedStream, mode: Mode) -> Result<Session> {
    let user = encrypted(w)?;
    let mut cfg = yamux::Config::default();
    cfg.set_max_num_streams(128)
        .set_max_connection_receive_window(Some(64 * 1024 * 1024))
        .set_split_send_size(16 * 1024)
        .set_read_after_close(false);
    Ok(Connection::new(user.compat(), cfg, mode))
}

pub fn client(w: FramedStream) -> Result<Dialer> {
    let mut mux = start(w, Mode::Client)?;
    let (tx, mut rx) = mpsc::channel::<oneshot::Sender<Channel>>(64);
    let dialer = Dialer {
        tx,
        ended_by_host: Arc::new(AtomicBool::new(false)),
    };
    let ended = dialer.ended_by_host.clone();
    tokio::spawn(async move {
        let mut pending = None;
        let result = poll_fn(|cx| -> Poll<Result<()>> {
            loop {
                match mux.poll_next_inbound(cx) {
                    Poll::Ready(None) => return Poll::Ready(Ok(())),
                    Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(e.into())),
                    Poll::Ready(Some(Ok(_))) => {
                        // The authenticated Host may only signal an intentional
                        // close. Never read, execute or forward a reverse stream.
                        ended.store(true, Ordering::Release);
                        return Poll::Ready(Ok(()));
                    }
                    Poll::Pending => {}
                }
                if pending.is_none() {
                    match rx.poll_recv(cx) {
                        Poll::Ready(Some(dst)) => pending = Some(dst),
                        Poll::Ready(None) => return mux.poll_close(cx).map_err(Into::into),
                        Poll::Pending => return Poll::Pending,
                    }
                }
                match mux.poll_new_outbound(cx) {
                    Poll::Ready(Ok(stream)) => {
                        if let Some(dst) = pending.take() {
                            let _ = dst.send(stream.compat());
                        }
                    }
                    Poll::Ready(Err(e)) => return Poll::Ready(Err(e.into())),
                    Poll::Pending => return Poll::Pending,
                }
            }
        })
        .await;
        if let Err(e) = result {
            crate::diagnostics::stream_error!(L::Controller, e)
        }
    });
    Ok(dialer)
}
pub async fn open(tx: &Dialer, name: &str) -> Result<Channel> {
    ensure!(valid_service(name), "bad service");
    timeout(DEADLINE, async {
        let (send, recv) = oneshot::channel();
        tx.tx
            .send(send)
            .await
            .map_err(|_| anyhow::anyhow!("disconnected"))?;
        let mut stream = recv.await?;
        stream.write_all(format!("{name}\n").as_bytes()).await?;
        stream.flush().await?;
        ensure!(
            read_name(&mut stream).await? == "OK",
            "service unavailable or access denied"
        );
        Ok(stream)
    })
    .await?
}
pub async fn read_name(stream: &mut (impl AsyncRead + Unpin)) -> Result<String> {
    let mut b = Vec::with_capacity(32);
    while b.len() <= 96 {
        let v = stream.read_u8().await?;
        if v == b'\n' {
            let s = String::from_utf8(b)?;
            ensure!(valid_service(&s), "invalid name");
            return Ok(s);
        }
        b.push(v);
    }
    bail!("service name too long")
}
async fn local_service_name(stream: &mut (impl AsyncRead + Unpin)) -> Result<Option<String>> {
    let mut first = [0; 1];
    if stream.read(&mut first).await? == 0 {
        return Ok(None);
    }
    read_name(&mut first.as_slice().chain(stream))
        .await
        .map(Some)
}
#[tokio::test]
async fn only_a_local_close_before_the_first_byte_is_a_clean_cancel() {
    assert!(local_service_name(&mut &b""[..]).await.unwrap().is_none());
    assert!(read_name(&mut &b""[..]).await.is_err());
    assert!(local_service_name(&mut &b"echo"[..]).await.is_err());
    assert!(local_service_name(&mut &b"\n"[..]).await.is_err());
    let mut data = &b"echo\npayload"[..];
    assert_eq!(
        local_service_name(&mut data).await.unwrap().as_deref(),
        Some("echo")
    );
    assert_eq!(data, b"payload");
}
async fn handle(
    mut ch: Channel,
    c: Arc<Config>,
    peer: Arc<str>,
    session: uuid::Uuid,
    hub: Arc<ApprovalHub>,
) -> Result<()> {
    let name = timeout(DEADLINE, read_name(&mut ch)).await??;
    if name == ADMIN_SERVICE && hub.delegated(session) {
        ch.write_all(b"OK\n").await?;
        ch.flush().await?;
        crate::approval::handle_admin_conn(ch, hub, Some(session)).await;
        return Ok(());
    }
    if name == ADMIN_SERVICE || !c.allowed(&peer, &name) {
        ch.write_all(b"DENIED\n").await?;
        ch.shutdown().await?;
        return Ok(());
    }
    let path = &c.services[&name];
    if path == "builtin:echo" {
        ch.write_all(b"OK\n").await?;
        let (mut r, mut w) = io::split(ch);
        io::copy(&mut r, &mut w).await?;
        w.shutdown().await?;
        return Ok(());
    }
    // A scoped service receives a trusted local preamble. The requesting
    // peer cannot choose the session identifier or synthesize the preamble.
    let scoped = path.strip_prefix("scoped:");
    let mut local = timeout(DEADLINE, ipc::dial(scoped.unwrap_or(path))).await??;
    if scoped.is_some() {
        timeout(DEADLINE, async {
            local
                .write_all(format!("NEKO/1 {session} {peer}\n").as_bytes())
                .await?;
            ensure!(
                read_name(&mut local).await? == "OK",
                "service rejected context"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await??;
    }
    ch.write_all(b"OK\n").await?;
    io::copy_bidirectional(&mut ch, &mut local).await?;
    Ok(())
}
pub async fn serve(
    w: FramedStream,
    c: Arc<Config>,
    controller: Controller,
    hub: Arc<ApprovalHub>,
) -> Result<()> {
    let mut mux = start(w, Mode::Server)?;
    let mut tasks = JoinSet::new();
    let peer: Arc<str> = controller.key.as_str().into();
    let mut session = hub.online(controller)?;
    crate::diagnostics::debug(L::Host, L::Established);
    loop {
        tokio::select! {
            biased;
            _=&mut session.disconnected=>{
                crate::diagnostics::debug(L::Host, L::Disconnected);
                tasks.shutdown().await;
                // A single reverse open is terminal even for early v1 clients.
                // Flushing it is best-effort; never block an owner disconnect.
                let _=timeout(Duration::from_millis(750),async {
                    let mut notice=poll_fn(|cx|mux.poll_new_outbound(cx)).await?.compat();
                    notice.write_all(b"DISCONNECT\n").await?;
                    poll_fn(|cx| mux.poll_close(cx)).await?;
                    Ok::<_,anyhow::Error>(())
                }).await;
                return Ok(());
            }
            value=poll_fn(|cx|mux.poll_next_inbound(cx))=>{
                let Some(stream)=value else{break};
                tasks.spawn(handle(stream?.compat(),c.clone(),peer.clone(),session.id,hub.clone()));
            }
            Some(r)=tasks.join_next(),if !tasks.is_empty()=>{if let Err(e)=r?{crate::diagnostics::stream_error!(L::Service, e)}}
        }
    }
    Ok(())
}
pub async fn bridge(mut local: impl AsyncRead + AsyncWrite + Unpin, tx: Dialer) -> Result<()> {
    // Local pipe probes and cancelled opens can close before sending anything.
    // No remote stream is allocated for them. Partial frames still fail.
    let Some(name) = timeout(DEADLINE, local_service_name(&mut local))
        .await?
        .context("reading local service name")?
    else {
        return Ok(());
    };
    let mut ch = match open(&tx, &name).await {
        Ok(s) => s,
        Err(e) => {
            local
                .write_all(b"DENIED\n")
                .await
                .context("sending local refusal")?;
            return Err(e.context("opening remote service"));
        }
    };
    local
        .write_all(b"OK\n")
        .await
        .context("acknowledging local service")?;
    io::copy_bidirectional(&mut local, &mut ch)
        .await
        .context("forwarding service stream")?;
    Ok(())
}
