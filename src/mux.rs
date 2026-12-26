use crate::{
    identity::{valid_service, Config},
    ipc,
};
use anyhow::{bail, ensure, Context, Result};
use futures::{future::poll_fn, SinkExt, StreamExt};
use hbb_common::tcp::FramedStream;
use std::{sync::Arc, task::Poll};
use tokio::{
    io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream},
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::{timeout, Duration},
};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Connection, Mode};

pub type Channel = Compat<yamux::Stream>;
pub type Dialer = mpsc::Sender<oneshot::Sender<Channel>>;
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
            eprintln!("transport: {e}")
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
    tokio::spawn(async move {
        let mut pending = None;
        let result = poll_fn(|cx| -> Poll<Result<()>> {
            loop {
                match mux.poll_next_inbound(cx) {
                    Poll::Ready(None) => return Poll::Ready(Ok(())),
                    Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(e.into())),
                    Poll::Ready(Some(Ok(_))) => {
                        return Poll::Ready(Err(anyhow::anyhow!("unexpected reverse open")))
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
            eprintln!("session: {e}")
        }
    });
    Ok(tx)
}
pub async fn open(tx: &Dialer, name: &str) -> Result<Channel> {
    ensure!(valid_service(name), "bad service");
    timeout(DEADLINE, async {
        let (send, recv) = oneshot::channel();
        tx.send(send)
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
async fn handle(
    mut ch: Channel,
    c: Arc<Config>,
    peer: Arc<str>,
    session: uuid::Uuid,
) -> Result<()> {
    let name = timeout(DEADLINE, read_name(&mut ch)).await??;
    if !c.allowed(&peer, &name) {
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
pub async fn serve(w: FramedStream, c: Arc<Config>, key: String) -> Result<()> {
    let mut mux = start(w, Mode::Server)?;
    let mut tasks = JoinSet::new();
    let peer: Arc<str> = key.into();
    let session = uuid::Uuid::new_v4();
    loop {
        tokio::select! {
            value=poll_fn(|cx|mux.poll_next_inbound(cx))=>{
                let Some(stream)=value else{break};
                tasks.spawn(handle(stream?.compat(),c.clone(),peer.clone(),session));
            }
            Some(r)=tasks.join_next(),if !tasks.is_empty()=>{if let Err(e)=r?{eprintln!("service: {e}")}}
        }
    }
    Ok(())
}
pub async fn bridge(mut local: impl AsyncRead + AsyncWrite + Unpin, tx: Dialer) -> Result<()> {
    let name = timeout(DEADLINE, read_name(&mut local)).await??;
    let mut ch = match open(&tx, &name).await {
        Ok(s) => s,
        Err(e) => {
            local.write_all(b"DENIED\n").await?;
            return Err(e);
        }
    };
    local.write_all(b"OK\n").await?;
    io::copy_bidirectional(&mut local, &mut ch).await?;
    Ok(())
}
