//! Shared CLI and embedded Host. Dropping the future ends its session set.
use crate::log_locale::Message as L;
use crate::{
    approval, diagnostics,
    identity::{self, Access, Config},
    legacy, mux, network,
};
use anyhow::{ensure, Context, Result};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::{
    sync::{mpsc, Semaphore},
    time::{timeout, Duration},
};

pub async fn serve(path: &Path, registered: Option<Arc<AtomicBool>>) -> Result<()> {
    let limits = identity::Attempts::default();
    let slots = Arc::new(Semaphore::new(32));
    let mut registration = diagnostics::Incident::default();
    loop {
        let mut c = Arc::new(Config::load(path)?);
        ensure!(c.can_serve(), "create a host config with init --host");
        let (tx, mut rx) = mpsc::channel(16);
        let hub = approval::ApprovalHub::for_runtime(path, &c, registered.is_some())?;
        let admin_ep = approval::admin_ipc_endpoint(path);
        let mut admin = Box::pin(approval::admin_listener(admin_ep, hub.clone())?);
        // Obtain the temporary password via the local owner-only IPC, never via logs.
        let mut listener = Box::pin(network::listen_observed(
            c.clone(),
            tx,
            registered.clone(),
            &mut registration,
        ));
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut sessions = tokio::task::JoinSet::new();
        let outcome = loop {
            tokio::select! {
                result=&mut admin=>return result.context("admin IPC"),
                _=tick.tick()=>{
                    let next=Config::load(path)?;
                    if *c!=next{
                        diagnostics::info(L::Sharing, L::ConfigChanged);
                        sessions.shutdown().await;
                        if !next.can_serve()||!c.same_registration(&next)||c.auth_mode!=next.auth_mode{break Ok(())}
                        // A service ACL change must not discard the registered UDP mapping.
                        c=Arc::new(next);
                    }
                }
                result=&mut listener=>break result,
                Some(r)=sessions.join_next(), if !sessions.is_empty()=>match r{
                    Ok(Ok(()))=>{},
                    Ok(Err(e))=>diagnostics::stream_error!(L::Host, e),
                    Err(_)=>diagnostics::warning!(L::Host, "{}", L::TaskFailed),
                },
                Some((mut w,policy))=rx.recv()=>{
                    let Ok(slot)=slots.clone().try_acquire_owned() else{continue};
                    let (c,attempts,hub)=(c.clone(),limits.clone(),hub.clone());
                    sessions.spawn(async move {
                        let _slot=slot;
                        match timeout(Duration::from_secs(120),identity::accept_with_hub(&mut w,&c,&attempts,policy,Some(&hub))).await??{
                            Access::Named(controller)=>mux::serve(w,c,controller,hub).await,
                            Access::Legacy(lr,_lease)=>legacy::serve(w,c,*lr).await,
                            Access::Baseline(_lease)=>{
                                let (mut r,mut out)=tokio::io::split(mux::encrypted(w)?);
                                tokio::io::copy(&mut r,&mut out).await?;
                                Ok(())
                            }
                        }
                    });
                }
            }
        };
        // Windows completes cancellation of pending named-pipe IO asynchronously.
        // Drop the actual listeners before the retry delay, not just their Pin refs.
        drop(admin);
        drop(listener);
        if let Some(flag) = &registered {
            flag.store(false, Ordering::Release);
        }
        if let Err(error) = outcome {
            registration.failed(
                network::REGISTRATION,
                format_args!("{} {}", diagnostics::reason(&error), L::ShareRetry),
            );
        }
        sessions.shutdown().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
