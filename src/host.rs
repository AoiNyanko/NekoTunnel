//! Shared CLI and embedded Host. Dropping the future ends its session set.
use crate::{
    approval,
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
    loop {
        let mut c = Arc::new(Config::load(path)?);
        ensure!(c.can_serve(), "create a host config with init --host");
        let (tx, mut rx) = mpsc::channel(16);
        let hub = approval::ApprovalHub::with_mode(c.id.clone(), c.auth_mode);
        let admin_ep = approval::admin_ipc_endpoint(path);
        let admin = approval::admin_listener(admin_ep, hub.clone())?;
        tokio::pin!(admin);
        // Obtain the temporary password via the local owner-only IPC, never via logs.
        let listener = network::listen(c.clone(), tx, registered.clone());
        tokio::pin!(listener);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                result=&mut admin=>return result.context("admin IPC"),
                _=tick.tick()=>{
                    let next=Config::load(path)?;
                    if *c!=next{
                        eprintln!("policy changed; closing sessions");
                        sessions.shutdown().await;
                        if !next.can_serve()||!c.same_registration(&next)||c.auth_mode!=next.auth_mode{break}
                        // A service ACL change must not discard the registered UDP mapping.
                        c=Arc::new(next);
                    }
                }
                r=&mut listener=>{if let Err(e)=r{eprintln!("registration: {e}")}break}
                Some(r)=sessions.join_next(), if !sessions.is_empty()=>match r{Ok(Ok(()))=>{},Ok(Err(e))=>eprintln!("peer: {e}"),Err(e)=>eprintln!("task: {e}")},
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
        }
        if let Some(flag) = &registered {
            flag.store(false, Ordering::Release);
        }
        sessions.shutdown().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
