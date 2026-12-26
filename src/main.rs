use nekotunnel::{identity, ipc, legacy, mux, network};
mod bench;
use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use identity::{Access, Config};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, Semaphore},
    time::{timeout, Duration},
};

#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(short, long, default_value = "neko.json")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Generate a new device. Host password is read from stdin.
    Init {
        #[arg(long)]
        server: String,
        #[arg(long)]
        relay: String,
        #[arg(long)]
        key: String,
        #[arg(long)]
        host: bool,
    },
    /// Show only the device ID and public key.
    Info,
    /// Map a service to a local IPC endpoint. Prefix the endpoint with scoped: for trusted session metadata.
    Service { name: String, endpoint: String },
    /// Replace this controller's complete list of allowed services.
    Grant {
        public: String,
        #[arg(required = true)]
        services: Vec<String>,
    },
    /// Remove application access for a public key. Reloading drops active sessions.
    Revoke { public: String },
    /// Register this headless device and accept authenticated sessions.
    Serve,
    /// Expose named streams to the current user. First line on the socket names the service.
    Connect {
        peer: String,
        #[arg(long)]
        ipc: String,
        #[arg(long, value_enum, default_value = "auto")]
        route: network::Route,
    },
    /// Measure encrypted echo. Only available when builtin:echo is explicitly granted.
    Bench {
        peer: String,
        #[arg(long, value_enum)]
        route: network::Route,
        #[arg(long, value_enum)]
        load: bench::Load,
        #[arg(long,default_value="60",value_parser=clap::value_parser!(u64).range(1..=600))]
        seconds: u64,
        #[arg(long,default_value="128",value_parser=clap::value_parser!(u32).range(128..=4096))]
        window_kib: u32,
    },
    /// Check exact bytes, service ACLs and independent concurrent streams.
    Check {
        peer: String,
        #[arg(long, value_enum, default_value = "auto")]
        route: network::Route,
    },
}
async fn check(tx: mux::Dialer) -> Result<()> {
    ensure!(mux::open(&tx, "not-allowed").await.is_err(), "ACL failed");
    let mut tasks = tokio::task::JoinSet::new();
    for k in 0..8 {
        let tx = tx.clone();
        tasks.spawn(async move {
            let mut s = mux::open(&tx, "echo").await?;
            let (mut r, mut w) = tokio::io::split(&mut s);
            let bytes: Vec<u8> = (0..524288).map(|n| (n % 251 + k) as u8).collect();
            let mut got = Vec::new();
            tokio::try_join!(
                async {
                    w.write_all(&bytes).await?;
                    w.shutdown().await
                },
                r.read_to_end(&mut got)
            )?;
            ensure!(got == bytes, "echo corrupt");
            Ok::<_, anyhow::Error>(())
        });
    }
    while let Some(r) = tasks.join_next().await {
        r??
    }
    println!("PASS access denied, 8 full-duplex streams, 4 MiB exact, half-close");
    Ok(())
}
async fn serve(path: &Path) -> Result<()> {
    let limits = identity::Attempts::default();
    let slots = Arc::new(Semaphore::new(32));
    loop {
        let mut c = Arc::new(Config::load(path)?);
        ensure!(c.can_serve(), "create a host config with init --host");
        let (tx, mut rx) = mpsc::channel(16);
        let listener = network::listen(c.clone(), tx);
        tokio::pin!(listener);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _=tokio::signal::ctrl_c()=>return Ok(()),
                _=tick.tick()=>{
                    let next=Config::load(path)?;
                    if *c!=next{
                        eprintln!("policy changed; closing sessions");
                        sessions.shutdown().await;
                        if !next.can_serve()||!c.same_registration(&next){break}
                        // A service ACL change must not discard the registered UDP mapping.
                        c=Arc::new(next);
                    }
                }
                r=&mut listener=>{if let Err(e)=r{eprintln!("registration: {e}")}break}
                Some(r)=sessions.join_next(), if !sessions.is_empty()=>match r{Ok(Ok(()))=>{},Ok(Err(e))=>eprintln!("peer: {e}"),Err(e)=>eprintln!("task: {e}")},
                Some((mut w,policy))=rx.recv()=>{
                    let Ok(slot)=slots.clone().try_acquire_owned() else{continue};
                    let (c,attempts)=(c.clone(),limits.clone());
                    sessions.spawn(async move {
                        let _slot=slot;
                        match timeout(Duration::from_secs(30),identity::accept(&mut w,&c,&attempts,policy)).await??{
                            Access::Named(key)=>mux::serve(w,c,key).await,
                            Access::Legacy(lr)=>legacy::serve(w,c,*lr).await,
                            Access::Baseline=>{
                                let (mut r,mut out)=tokio::io::split(mux::encrypted(w)?);
                                tokio::io::copy(&mut r,&mut out).await?;
                                Ok(())
                            }
                        }
                    });
                }
            }
        }
        sessions.shutdown().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    hbb_common::sodiumoxide::init().map_err(|_| anyhow::anyhow!("libsodium unavailable"))?;
    let args = Args::parse();
    match args.command {
        Command::Init {
            server,
            relay,
            key,
            host,
        } => identity::create(&args.config, server, relay, key, host),
        Command::Info => Config::load(&args.config)?.show(),
        Command::Service { name, endpoint } => {
            let mut c = Config::load(&args.config)?;
            ensure!(c.can_serve(), "expected a host config");
            c.services.insert(name, endpoint);
            c.store(&args.config)
        }
        Command::Grant { public, services } => {
            let mut c = Config::load(&args.config)?;
            ensure!(c.can_serve(), "expected a host config");
            c.grants.insert(public, services);
            c.store(&args.config)
        }
        Command::Revoke { public } => {
            let mut c = Config::load(&args.config)?;
            ensure!(c.grants.remove(&public).is_some(), "no such grant");
            c.store(&args.config)
        }
        Command::Serve => serve(&args.config).await,
        Command::Connect {
            ref peer, route, ..
        }
        | Command::Check { ref peer, route }
        | Command::Bench {
            ref peer, route, ..
        } => {
            let c = Config::load(&args.config)?;
            let password = identity::password()?;
            let (mut w, cert, path) = network::dial(&c, peer, route).await.context("rendezvous")?;
            let baseline = matches!(
                args.command,
                Command::Bench {
                    load: bench::Load::Raw,
                    ..
                }
            );
            timeout(
                Duration::from_secs(15),
                identity::dial(
                    &mut w,
                    &c,
                    peer,
                    &cert,
                    &password,
                    std::env::var("NEKO_OTP").ok(),
                    baseline,
                ),
            )
            .await
            .context("identity timeout")??;
            drop(password);
            eprintln!("authenticated path={path} kx=1");
            if let Command::Bench {
                load,
                seconds,
                window_kib,
                ..
            } = args.command
            {
                return timeout(
                    Duration::from_secs(seconds + 45),
                    bench::run(w, load, path, seconds, window_kib),
                )
                .await?;
            }
            let tx = mux::client(w)?;
            if let Command::Connect { ipc, .. } = args.command {
                ipc::listen(&ipc, tx).await
            } else {
                timeout(Duration::from_secs(40), check(tx)).await?
            }
        }
    }
}
