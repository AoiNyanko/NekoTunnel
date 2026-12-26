use anyhow::{ensure, Result};
use clap::ValueEnum;
use hbb_common::tcp::FramedStream;
use nekotunnel::mux;
use std::sync::Arc;
use tokio::{
    io::{self, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{sleep, Duration, Instant},
};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Load {
    Raw,
    One,
    Eight,
    Mixed,
    Idle,
    Stalled,
}

const SIZE: usize = 16 * 1024;
async fn transfer(
    s: impl AsyncRead + AsyncWrite + Unpin,
    seed: u8,
    end: Instant,
    limit: usize,
) -> Result<usize> {
    let (mut r, mut w) = io::split(s);
    let sem = Arc::new(tokio::sync::Semaphore::new(limit));
    // The same outstanding-byte budget applies to all modes together.
    let send = async {
        let mut b = vec![seed; SIZE];
        let mut i = 0usize;
        while Instant::now() < end {
            let permit = sem.acquire().await?;
            b[..8].copy_from_slice(&i.to_le_bytes());
            w.write_all(&b).await?;
            permit.forget();
            i += 1;
        }
        // Do not depend on EOF from a raw encrypted channel. Wait for a final echoed marker.
        b[..8].copy_from_slice(&usize::MAX.to_le_bytes());
        w.write_all(&b).await?;
        w.flush().await?;
        Ok::<_, anyhow::Error>(i)
    };
    let recv = async {
        let mut b = vec![0; SIZE];
        let mut expected = vec![seed; SIZE];
        let mut i = 0usize;
        loop {
            let n = r.read(&mut b).await?;
            ensure!(n > 0, "echo ended before marker");
            r.read_exact(&mut b[n..]).await?;
            if b[..8] == usize::MAX.to_le_bytes() {
                break;
            }
            expected[..8].copy_from_slice(&i.to_le_bytes());
            ensure!(b == expected, "echo failed integrity check");
            sem.add_permits(1);
            i += 1
        }
        Ok::<_, anyhow::Error>(i)
    };
    let (written, read) = tokio::try_join!(send, recv)?;
    ensure!(written == read, "truncated echo");
    Ok(read * SIZE)
}

pub async fn run(w: FramedStream, load: Load, path: &str, seconds: u64, window: u32) -> Result<()> {
    let mut streams = vec![];
    let mut ping = None;
    let mut stalled = None;
    let mut raw = None;
    let mut keep = None;
    if matches!(load, Load::Raw) {
        raw = Some(mux::encrypted(w)?);
    } else {
        let tx = mux::client(w)?;
        let count = match load {
            Load::Eight => 8,
            Load::Idle | Load::Stalled => 0,
            _ => 1,
        };
        for _ in 0..count {
            streams.push(mux::open(&tx, "echo").await?)
        }
        if matches!(load, Load::Mixed | Load::Idle | Load::Stalled) {
            ping = Some(mux::open(&tx, "echo").await?)
        }
        if matches!(load, Load::Stalled) {
            stalled = Some(mux::open(&tx, "echo").await?)
        }
        keep = Some(tx);
    }
    let start = Instant::now();
    let end = start + Duration::from_secs(seconds);
    let mut tasks = tokio::task::JoinSet::new();
    let blocks = window as usize * 1024 / SIZE;
    if let Some(s) = raw {
        tasks.spawn(transfer(s, 63, end, blocks));
    }
    let n = streams.len();
    for (i, s) in streams.into_iter().enumerate() {
        tasks.spawn(transfer(s, i as u8, end, blocks / n));
    }
    let slow = stalled.map(|mut s| {
        tokio::spawn(async move {
            let buf = [0; SIZE];
            while s.write_all(&buf).await.is_ok() {}
        })
    });
    let mut ms = vec![];
    if let Some(mut ch) = ping {
        while Instant::now() < end {
            let begin = Instant::now();
            ch.write_all(b"check").await?;
            let mut bytes = [0; 5];
            ch.read_exact(&mut bytes).await?;
            ensure!(&bytes == b"check", "bad ping reply");
            ms.push(begin.elapsed().as_secs_f64() * 1000.);
            sleep(Duration::from_millis(25)).await;
        }
    }
    if let Some(t) = slow {
        t.abort()
    }
    let mut total = 0;
    while let Some(r) = tasks.join_next().await {
        total += r??
    }
    let duration = start.elapsed().as_secs_f64();
    ms.sort_by(f64::total_cmp);
    let p = |i: usize| ms.get(ms.len() * i / 100).copied();
    println!(
        "{}",
        serde_json::json!({"path":path,"load":format!("{load:?}"),"seconds":duration,"bytes_checked":total,
        "mib_s":total as f64/duration/1048576.0,"p50_ms":p(50),"p95_ms":p(95),"p99_ms":p(99),"samples":ms.len(),"window_kib":window})
    );
    drop(keep);
    Ok(())
}
