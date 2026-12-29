use crate::log_locale::Message as L;
use crate::mux::{bridge, Dialer};
use anyhow::{ensure, Result};
use tokio::task::JoinSet;

#[cfg(unix)]
pub async fn dial(path: &str) -> Result<tokio::net::UnixStream> {
    use std::os::unix::fs::MetadataExt;
    let s = tokio::net::UnixStream::connect(path).await?;
    ensure!(
        s.peer_cred()?.uid() == std::fs::metadata("/proc/self")?.uid(),
        "unexpected service user"
    );
    Ok(s)
}
#[cfg(windows)]
pub async fn dial(path: &str) -> Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    use tokio::net::windows::named_pipe::ClientOptions;
    use tokio::time::{sleep, Duration, Instant};
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    ensure!(
        path.starts_with(r"\\.\pipe\neko-"),
        "only local Neko pipes are allowed"
    );
    // During a burst, all pipe instances may be taken before the server
    // creates the next one. Retry only this pre-connect error. Once a handle
    // exists, neither the session preamble nor application data is replayed.
    let until = Instant::now() + Duration::from_secs(2);
    let mut delay = Duration::from_millis(5);
    loop {
        match ClientOptions::new().open(path) {
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < until =>
            {
                sleep(delay).await;
                delay = (delay * 2).min(Duration::from_millis(40));
            }
            result => return Ok(result?),
        }
    }
}

#[cfg(all(test, windows))]
#[tokio::test]
async fn busy_pipe_waits_for_the_next_instance_before_sending() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::{timeout, Duration};
    let path = format!(r"\\.\pipe\neko-{}", uuid::Uuid::new_v4());
    let first = pipe(&path, true)?;
    let _occupied = dial(&path).await?;
    first.connect().await?;
    let next = dial(&path);
    tokio::pin!(next);
    assert!(timeout(Duration::from_millis(80), &mut next).await.is_err());
    let mut second = pipe(&path, false)?;
    let mut client = timeout(Duration::from_secs(2), next).await??;
    second.connect().await?;
    client.write_all(b"ping").await?;
    let mut message = [0; 4];
    second.read_exact(&mut message).await?;
    assert_eq!(&message, b"ping");
    Ok(())
}

#[cfg(windows)]
pub(crate) fn pipe(
    path: &str,
    first: bool,
) -> Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SECURITY_ATTRIBUTES,
        },
    };
    ensure!(
        path.starts_with(r"\\.\pipe\neko-"),
        "use a local neko- named pipe"
    );
    let dacl: Vec<u16> = "D:P(A;;GA;;;OW)\0".encode_utf16().collect();
    let mut sd = std::ptr::null_mut();
    // Protected DACL grants only the object's owner. CreateNamedPipe copies it.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            dacl.as_ptr(),
            1,
            &mut sd,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut attr = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let r = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(first)
            .create_with_security_attributes_raw(
                path,
                (&mut attr as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(sd);
        Ok(r?)
    }
}
#[cfg(unix)]
pub(crate) struct Cleanup(pub(crate) String);
#[cfg(unix)]
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            crate::diagnostics::warning!(L::Ipc, "{} ({:?})", L::Cleanup, e.kind())
        }
    }
}
pub async fn listen(path: &str, tx: Dialer) -> Result<()> {
    #[cfg(unix)]
    let (server, _guard) = {
        use std::os::unix::fs::PermissionsExt;
        let server = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        (server, Cleanup(path.to_owned()))
    };
    #[cfg(windows)]
    let mut server = pipe(path, true)?;
    println!("READY ipc");
    let mut tasks = JoinSet::new();
    loop {
        #[cfg(unix)]
        let accept = async { server.accept().await.map(|(s, _)| s) };
        #[cfg(windows)]
        let accept = async {
            server.connect().await?;
            Ok::<_, anyhow::Error>(std::mem::replace(&mut server, pipe(path, false)?))
        };
        tokio::select! {
            s=accept, if tasks.len()<128=>{tasks.spawn(bridge(s?,tx.clone()));}
            Some(r)=tasks.join_next(), if !tasks.is_empty()=>{ if let Err(e)=r?{crate::diagnostics::stream_error!(L::Forward, e)} }
            by_host=tx.closed()=>{
                if by_host {
                    println!("CLOSED owner");
                    return Ok(());
                }
                anyhow::bail!("session closed")
            },
            _=tokio::signal::ctrl_c()=>return Ok(())
        }
    }
}
