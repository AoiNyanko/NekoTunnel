use anyhow::{bail, ensure, Result};
use base::message_proto as rd;
use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
    process::Stdio,
};
use tokio::{
    io::unix::AsyncFd,
    process::{Child, Command},
};

// One PTY per classic terminal connection. No persistence, admin elevation,
// process arguments from the network or inherited Host credentials.
struct Pty {
    id: i32,
    master: AsyncFd<File>,
    child: Child,
}
#[derive(Default)]
pub struct Session(Option<Pty>);

fn size(rows: u32, cols: u32) -> libc::winsize {
    libc::winsize {
        ws_row: rows.clamp(1, 512) as u16,
        ws_col: cols.clamp(1, 1024) as u16,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}
fn spawn(open: &rd::OpenTerminal) -> Result<Pty> {
    // SAFETY: openpty initializes two distinct owned descriptors on success.
    // No name buffer is supplied. Child setup uses async-signal-safe syscalls.
    let (master, slave) = unsafe {
        ensure!(libc::geteuid() != 0, "root terminal refused");
        let (mut m, mut s) = (-1, -1);
        if libc::openpty(
            &mut m,
            &mut s,
            std::ptr::null_mut(),
            std::ptr::null(),
            &size(open.rows, open.cols),
        ) != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        (File::from_raw_fd(m), File::from_raw_fd(s))
    };
    use rustix::fs::{fcntl_setfl, OFlags};
    for fd in [&master, &slave] {
        rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::CLOEXEC)?;
    }
    fcntl_setfl(&master, OFlags::NONBLOCK)?;
    let home = std::env::var_os("HOME").unwrap_or_else(|| "/".into());
    let mut cmd = Command::new("/bin/bash");
    cmd.kill_on_drop(true)
        .current_dir(&home)
        .env_clear()
        .env("TERM", "xterm-256color")
        .env("HOME", home)
        .env("LANG", "C.UTF-8")
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .arg("-i")
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // SAFETY: fd 0 is the slave in the child. No allocations or locks after fork.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(Pty {
        id: open.terminal_id,
        master: AsyncFd::new(master)?,
        child: cmd.spawn()?,
    })
}
fn msg(union: rd::terminal_response::Union) -> rd::Message {
    let mut msg = rd::Message::new();
    msg.set_terminal_response(rd::TerminalResponse {
        union: Some(union),
        ..Default::default()
    });
    msg
}
fn closed(id: i32) -> rd::Message {
    msg(rd::terminal_response::Union::Closed(rd::TerminalClosed {
        terminal_id: id,
        ..Default::default()
    }))
}
impl Session {
    pub async fn input(&mut self, a: rd::TerminalAction) -> Result<Option<rd::Message>> {
        use rd::terminal_action::Union::*;
        match a.union {
            Some(Open(open)) => {
                let mut response = rd::TerminalOpened {
                    terminal_id: open.terminal_id,
                    ..Default::default()
                };
                if self.0.is_some() {
                    response.message = "Open a separate connection for another terminal".into()
                } else {
                    match spawn(&open) {
                        Ok(p) => {
                            response.success = true;
                            response.pid = p.child.id().unwrap_or_default();
                            self.0 = Some(p)
                        }
                        Err(_) => response.message = "Terminal unavailable for this user".into(),
                    }
                }
                return Ok(Some(msg(rd::terminal_response::Union::Opened(response))));
            }
            Some(Data(data)) => {
                let Some(p) = &self.0 else { return Ok(None) };
                ensure!(p.id == data.terminal_id, "wrong terminal");
                let bytes = if data.compressed {
                    zstd::bulk::decompress(&data.data, 256 * 1024)?
                } else {
                    data.data.to_vec()
                };
                let mut b = &bytes[..];
                while !b.is_empty() {
                    let n = p
                        .master
                        .async_io(tokio::io::Interest::WRITABLE, |fd| {
                            rustix::io::write(fd, b).map_err(Into::into)
                        })
                        .await?;
                    ensure!(n > 0, "terminal closed");
                    b = &b[n..];
                }
            }
            Some(Resize(r)) => {
                if let Some(p) = &self.0 {
                    ensure!(p.id == r.terminal_id, "wrong terminal");
                    // SAFETY: the master fd and dimensions are valid for this ioctl.
                    if unsafe {
                        libc::ioctl(
                            p.master.get_ref().as_raw_fd(),
                            libc::TIOCSWINSZ,
                            &size(r.rows, r.cols),
                        )
                    } < 0
                    {
                        bail!("PTY resize failed")
                    }
                }
            }
            Some(Close(c)) => {
                if self.0.as_ref().is_some_and(|p| p.id == c.terminal_id) {
                    self.0.take();
                    return Ok(Some(closed(c.terminal_id)));
                }
            }
            _ => {}
        }
        Ok(None)
    }
    pub async fn output(&mut self) -> Result<rd::Message> {
        let Some(p) = &self.0 else {
            return std::future::pending().await;
        };
        let id = p.id;
        let mut bytes = [0u8; 16384];
        let n = match p
            .master
            .async_io(tokio::io::Interest::READABLE, |fd| {
                rustix::io::read(fd, &mut bytes[..]).map_err(Into::into)
            })
            .await
        {
            Err(e) if e.raw_os_error() == Some(libc::EIO) => 0,
            x => x?,
        };
        if n == 0 {
            self.0.take();
            return Ok(closed(id));
        }
        Ok(msg(rd::terminal_response::Union::Data(rd::TerminalData {
            terminal_id: id,
            data: bytes[..n].to_vec().into(),
            ..Default::default()
        })))
    }
}
