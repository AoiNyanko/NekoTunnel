use nekotunnel::{approval, identity, ipc, mux, network};
mod bench;
use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use identity::Config;
use std::path::{Path, PathBuf};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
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
enum Filter {
    Status,
    /// Add a controller. With --key, require this controller's public key too.
    Add {
        id: String,
        #[arg(long)]
        key: Option<String>,
    },
    Remove {
        id: String,
    },
    Enable,
    /// Keep entries for later, but stop filtering. Available even when locked out.
    Disable,
}
#[derive(Subcommand)]
enum Command {
    /// Internal files.v2 fallback for volumes without hard links.
    #[cfg(windows)]
    #[command(hide = true)]
    PublishPartial {
        partial: PathBuf,
        destination: PathBuf,
    },
    /// Generate a new device. Host password is read from stdin.
    Init {
        /// RustDesk public server string, QR payload or JSON in a local file.
        #[arg(long,conflicts_with_all=["server","relay","api_server","key"])]
        server_config: Option<PathBuf>,
        #[arg(long, required_unless_present = "server_config")]
        server: Option<String>,
        #[arg(long, required_unless_present = "server_config")]
        relay: Option<String>,
        #[arg(long)]
        api_server: Option<String>,
        #[arg(long, required_unless_present = "server_config")]
        key: Option<String>,
        #[arg(long)]
        host: bool,
    },
    /// Print public RustDesk server settings. --qr adds the config= prefix.
    ExportServer {
        #[arg(long)]
        qr: bool,
    },
    /// Update server settings from a RustDesk string or JSON on stdin.
    ImportServer,
    /// Manage the optional controller ID filter locally.
    Allowlist {
        #[command(subcommand)]
        action: Filter,
    },
    /// Rotate the host password using stdin or NEKO_PASSWORD.
    Passwd,
    /// Show or change classic Linux services. Use --files off to disable.
    Legacy {
        #[arg(long,action=clap::ArgAction::Set)]
        terminal: Option<bool>,
        #[arg(long,action=clap::ArgAction::Set)]
        port_forward: Option<bool>,
        #[arg(long)]
        files: Option<PathBuf>,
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
    /// Manage pending manual-approval connection requests on a running host.
    Requests {
        #[command(subcommand)]
        action: RequestAction,
    },
    /// Inspect or refresh the temporary random password on a running host.
    Auth {
        #[command(subcommand)]
        action: AuthAction,
    },
    /// Expose named streams to the current user. First line on the socket names the service.
    Connect {
        peer: String,
        #[arg(long)]
        ipc: String,
        /// Ask the owner to admit this connection instead of reading a password.
        #[arg(long)]
        request_approval: bool,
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
// Node's rename may replace an existing file. MoveFileExW with no flags
// neither replaces a competing destination nor falls back to copying.
#[cfg(windows)]
fn publish_partial(partial: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let name = partial.file_name().and_then(|n| n.to_str()).unwrap_or("");
    ensure!(
        partial.is_absolute()
            && partial.parent() == destination.parent()
            && name.starts_with(".neko-")
            && name.ends_with(".partial")
            && partial.symlink_metadata()?.is_file(),
        "expected a sibling partial file"
    );
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let src = wide(partial);
    let dst = wide(destination);
    if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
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
#[derive(Subcommand)]
enum RequestAction {
    List,
    Approve {
        id: u64,
        /// Allow future manual requests by this signed ID and key for the same services.
        #[arg(long)]
        remember: bool,
    },
    /// Remove a device UUID from auth status, ending its sessions and trust.
    Forget {
        device: String,
    },
    Deny {
        id: u64,
    },
    /// Remember delegation across authenticated logins, or withdraw it offline.
    DeviceDelegation {
        device: String,
        #[arg(long)]
        enable: bool,
    },
    /// Allow this online session to approve other devices within its access scope.
    Delegate {
        session: String,
    },
    /// End this online session without changing the device's permanent grants.
    Disconnect {
        session: String,
    },
    /// Immediately withdraw an online session’s delegation.
    Revoke {
        session: String,
    },
}
#[derive(Subcommand)]
enum AuthAction {
    Status,
    Refresh,
    /// Persist the Host authentication policy. Changing it ends active sessions.
    Mode {
        #[arg(value_enum)]
        mode: approval::AuthMode,
    },
}
#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    hbb_common::sodiumoxide::init().map_err(|_| anyhow::anyhow!("libsodium unavailable"))?;
    let args = Args::parse();
    match args.command {
        Command::Init {
            server_config,
            server,
            relay,
            api_server,
            key,
            host,
        } => {
            if let Some(file) = server_config {
                let text = std::fs::read_to_string(file)?;
                Config::create_from_server(&args.config, &text, host)
            } else {
                identity::create(
                    &args.config,
                    server.context("--server required")?,
                    relay.context("--relay required")?,
                    api_server,
                    key.context("--key required")?,
                    host,
                )
            }
        }
        #[cfg(windows)]
        Command::PublishPartial {
            partial,
            destination,
        } => publish_partial(&partial, &destination),
        Command::ExportServer { qr } => {
            let c = Config::load(&args.config)?;
            println!("{}{}", if qr { "config=" } else { "" }, c.export_server()?);
            Ok(())
        }
        Command::ImportServer => {
            let mut c = Config::load(&args.config)?;
            let input = std::io::read_to_string(std::io::stdin())?;
            c.import_server(&input)?;
            c.store(&args.config)
        }
        Command::Passwd => {
            let mut c = Config::load(&args.config)?;
            c.set_password(&identity::password()?)?;
            c.store(&args.config)
        }
        Command::Legacy {
            terminal,
            port_forward,
            files,
        } => {
            let mut c = Config::load(&args.config)?;
            ensure!(c.can_serve(), "expected a host config");
            if terminal.is_some() || port_forward.is_some() || files.is_some() {
                if let Some(t) = terminal {
                    c.legacy_terminal = t
                }
                if let Some(p) = port_forward {
                    c.legacy_port_forward = p
                }
                if let Some(dir) = files {
                    c.legacy_files = (dir != Path::new("off")).then_some(dir)
                }
                c.store(&args.config)?;
            }
            println!(
                "{}",
                serde_json::json!({"files":c.legacy_files,"terminal":c.legacy_terminal,"port_forward":c.legacy_port_forward})
            );
            Ok(())
        }
        Command::Allowlist { action } => {
            let mut c = Config::load(&args.config)?;
            ensure!(c.can_serve(), "expected a host config");
            match action {
                Filter::Add { id, key } => {
                    ensure!(
                        !c.allowlist.ids.contains_key(&id),
                        "ID exists; remove it before replacing its pin"
                    );
                    c.allowlist.ids.insert(id, key);
                }
                Filter::Remove { id } => {
                    ensure!(c.allowlist.ids.remove(&id).is_some(), "ID not listed")
                }
                Filter::Enable => c.allowlist.enabled = true,
                Filter::Disable => c.allowlist.enabled = false,
                Filter::Status => {
                    println!("{}", serde_json::to_string(&c.allowlist)?);
                    return Ok(());
                }
            }
            c.store(&args.config)?;
            println!("{}", serde_json::to_string(&c.allowlist)?);
            Ok(())
        }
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
            if public != "*" && c.grants.contains_key("*") {
                // A removed explicit grant must not inherit the wildcard on the next login.
                c.grants.insert(public, vec![]);
            } else {
                ensure!(c.grants.remove(&public).is_some(), "no such grant");
            }
            c.store(&args.config)
        }
        Command::Serve => tokio::select! {
            result = nekotunnel::host::serve(&args.config, None) => result,
            _ = tokio::signal::ctrl_c() => Ok(()),
        },
        Command::Requests { action } => {
            let payload = match action {
                RequestAction::List => serde_json::json!({"cmd": "list"}),
                RequestAction::Approve { id, remember } => {
                    serde_json::json!({"cmd": if remember {"approve_remember"} else {"approve"}, "id": id})
                }
                RequestAction::Forget { device } => {
                    serde_json::json!({"cmd":"forget","device":device})
                }
                RequestAction::Deny { id } => serde_json::json!({"cmd": "deny", "id": id}),
                RequestAction::DeviceDelegation { device, enable } => {
                    serde_json::json!({"cmd":"device_delegation","device":device,"enable":enable})
                }
                RequestAction::Delegate { session } => {
                    serde_json::json!({"cmd": "delegate", "session": session})
                }
                RequestAction::Disconnect { session } => {
                    serde_json::json!({"cmd":"disconnect","session":session})
                }
                RequestAction::Revoke { session } => {
                    serde_json::json!({"cmd": "revoke", "session": session})
                }
            };
            println!("{}", approval::send_admin(&args.config, payload).await?);
            Ok(())
        }
        Command::Auth { action } => {
            let payload = match action {
                AuthAction::Status => serde_json::json!({"cmd": "status"}),
                AuthAction::Refresh => serde_json::json!({"cmd": "refresh_password"}),
                AuthAction::Mode { mode } => {
                    let mut c = Config::load(&args.config)?;
                    ensure!(c.can_serve(), "expected a host config");
                    c.auth_mode = mode;
                    c.store(&args.config)?;
                    println!("{}", serde_json::json!({"ok":true,"auth_mode":mode}));
                    return Ok(());
                }
            };
            println!("{}", approval::send_admin(&args.config, payload).await?);
            Ok(())
        }
        Command::Connect {
            ref peer, route, ..
        }
        | Command::Check { ref peer, route }
        | Command::Bench {
            ref peer, route, ..
        } => {
            let c = Config::load(&args.config)?;
            let manual = matches!(
                args.command,
                Command::Connect {
                    request_approval: true,
                    ..
                }
            );
            let password = if manual {
                String::new()
            } else {
                identity::password()?
            };
            ensure!(
                manual || !password.is_empty(),
                "use connect --request-approval to request admission"
            );
            let (mut w, cert, path) = network::dial(&c, peer, route).await.context("rendezvous")?;
            let baseline = matches!(
                args.command,
                Command::Bench {
                    load: bench::Load::Raw,
                    ..
                }
            );
            timeout(
                approval::login_timeout(manual),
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
