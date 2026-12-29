//! Console messages share a process with Harness. Never forward arbitrary
//! error text, addresses, server responses or credentials to the console.
use crate::log_locale::Message as L;
use std::{
    fmt::Display,
    io,
    sync::Mutex,
    time::{Duration, Instant},
};

pub fn debug_enabled() -> bool {
    matches!(std::env::var("NEKO_DEBUG").as_deref(), Ok("1" | "true"))
}

pub fn debug(area: L, message: impl Display) {
    if debug_enabled() {
        eprintln!("[NekoTunnel] [DEBUG] {area} · {message}");
    }
}

pub fn info(area: L, message: impl Display) {
    eprintln!("[NekoTunnel] [INFO] {area} · {message}");
}

// One bounded counter per call site. No map keyed by peer-controlled input.
#[derive(Default)]
pub(crate) struct Window {
    last: Option<Instant>,
    muted: u64,
}
impl Window {
    pub const fn new() -> Self {
        Self {
            last: None,
            muted: 0,
        }
    }
    fn take(&mut self, now: Instant, seconds: u64) -> Option<u64> {
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(seconds))
        {
            self.muted += 1;
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.muted))
    }
}

pub fn warn(window: &Mutex<Window>, area: L, message: impl Display) {
    let muted = window.lock().unwrap().take(Instant::now(), 60);
    match muted {
        None => debug(area, message),
        Some(0) => eprintln!("[NekoTunnel] [WARN] {area} · {message}"),
        Some(n) => eprintln!(
            "[NekoTunnel] [WARN] {area} · {message} {}",
            L::Muted.count(n)
        ),
    }
}
macro_rules! limited_warning {
    ($area:expr, $($arg:tt)*) => {{
        static WINDOW: std::sync::Mutex<$crate::diagnostics::Window> =
            std::sync::Mutex::new($crate::diagnostics::Window::new());
        $crate::diagnostics::warn(&WINDOW, $area, format_args!($($arg)*));
    }};
}
pub(crate) use limited_warning as warning;

// Health is tracked separately for each periodic operation in each Host.
#[derive(Default)]
pub struct Incident {
    window: Window,
    failures: u64,
}
impl Incident {
    pub fn failed(&mut self, area: L, message: impl Display) {
        self.failures += 1;
        match self.window.take(Instant::now(), 300) {
            None => debug(area, message),
            Some(_) if self.failures == 1 => eprintln!("[NekoTunnel] [WARN] {area} · {message}"),
            Some(_) => eprintln!(
                "[NekoTunnel] [WARN] {area} · {message} {}",
                L::Count.count(self.failures)
            ),
        }
    }
    pub fn recovered(&mut self, area: L) {
        if let Some(n) = self.finish() {
            info(
                area,
                if n == 1 {
                    L::RecoveredOnce.to_string()
                } else {
                    L::Recovered.count(n)
                },
            );
        }
    }
    fn finish(&mut self) -> Option<u64> {
        let n = std::mem::take(&mut self.failures);
        self.window = Window::new();
        (n > 0).then_some(n)
    }
}

pub fn reason(error: &anyhow::Error) -> L {
    classify(error).message()
}

pub enum Report {
    Quiet(L),
    Auth(L),
    Warning(L),
}
impl Report {
    fn message(self) -> L {
        match self {
            Self::Quiet(s) | Self::Auth(s) | Self::Warning(s) => s,
        }
    }
}

pub fn classify(error: &anyhow::Error) -> Report {
    use Report::*;
    for cause in error.chain() {
        let text = cause.to_string();
        match text.as_str() {
            "api request timeout" => return Warning(L::RequestTimeout),
            "API TCP connect" => return Warning(L::ApiUnreachable),
            "API TLS handshake" | "TLS certificate or handshake" => {
                if error.chain().any(|c| {
                    c.downcast_ref::<io::Error>()
                        .is_some_and(|e| e.kind() == io::ErrorKind::UnexpectedEof)
                }) {
                    return Warning(L::TlsClosed);
                }
                return Warning(L::TlsFailed);
            }
            "peer heartbeat expired" => return Warning(L::NoData),
            "hbbs unreachable" | "hbbs UDP registration unavailable" => {
                return Warning(L::IdTimeout)
            }
            "non-public relay requires an explicit local rule" => return Warning(L::PrivateRelay),
            "WebSocket upgrade" => return Warning(L::Upgrade),
            "invalid encrypted frame" => return Warning(L::BadFrame),
            "service unavailable or access denied" => return Warning(L::ServiceDenied),
            "login refused" | "legacy login refused" | "legacy mode refused" => {
                return Auth(L::Denied)
            }
            "login rate limit" => return Auth(L::RateLimited),
            "approval cancelled" => return Quiet(L::Cancelled),
            "i/o error: broken pipe" | "broken pipe" => return Quiet(L::BrokenPipe),
            "peer closed"
            | "legacy client closed"
            | "connection lost"
            | "session closed"
            | "connection is closed" => return Quiet(L::Closed),
            _ if text.starts_with("hbbs registration refused:") => return Warning(L::Refused),
            _ => {}
        }
        if cause.is::<tokio::time::error::Elapsed>() {
            return Warning(L::Timeout);
        }
        if let Some(e) = cause.downcast_ref::<io::Error>() {
            use io::ErrorKind::*;
            return match e.kind() {
                BrokenPipe | ConnectionReset | ConnectionAborted | NotConnected | UnexpectedEof => {
                    Quiet(L::Closed)
                }
                ConnectionRefused => Warning(L::ConnectionDenied),
                TimedOut => Warning(L::ConnectTimeout),
                PermissionDenied => Warning(L::Permission),
                NotFound => Warning(L::Missing),
                _ => Warning(L::Io),
            };
        }
    }
    Warning(L::Failed)
}

macro_rules! stream_error {
    ($area:expr, $error:expr) => {{
        use $crate::diagnostics::{classify, debug, warning, Report};
        match classify(&$error) {
            Report::Quiet(cause) => debug($area, cause),
            Report::Auth(cause) => warning!($crate::log_locale::Message::Login, "{}", cause),
            Report::Warning(cause) => warning!($area, "{}", cause),
        }
    }};
}
pub(crate) use stream_error;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_are_bounded_and_counted() {
        let mut window = Window::new();
        let t = Instant::now();
        assert_eq!(window.take(t, 60), Some(0));
        for _ in 0..3 {
            assert_eq!(window.take(t + Duration::from_secs(59), 60), None);
        }
        assert_eq!(window.take(t + Duration::from_secs(60), 60), Some(3));
    }

    #[test]
    fn recovery_only_follows_a_failure() {
        let mut api = Incident::default();
        let mut registration = Incident::default();
        api.failed(L::Heartbeat, L::Failed);
        api.failed(L::Heartbeat, L::Failed);
        assert_eq!(registration.finish(), None);
        assert_eq!(api.finish(), Some(2));
        assert_eq!(api.finish(), None);
    }

    #[test]
    fn disconnects_do_not_hide_real_faults() {
        for text in [
            "connection lost",
            "i/o error: broken pipe",
            "approval cancelled",
        ] {
            assert!(matches!(classify(&anyhow::anyhow!(text)), Report::Quiet(_)));
        }
        let mux = yamux::ConnectionError::Io(io::ErrorKind::BrokenPipe.into());
        assert!(matches!(classify(&mux.into()), Report::Quiet(_)));
        assert!(matches!(
            classify(&anyhow::anyhow!("peer heartbeat expired")),
            Report::Warning(_)
        ));
        assert!(matches!(
            classify(&anyhow::anyhow!("login refused")),
            Report::Auth(_)
        ));
    }

    #[test]
    fn raw_messages_never_reach_diagnostics() {
        let untrusted = "https://secret.example/path?token=PRIVATE\nforged";
        assert_eq!(reason(&anyhow::anyhow!(untrusted)), L::Failed);
        let closed = anyhow::Error::new(io::Error::new(io::ErrorKind::BrokenPipe, untrusted));
        assert_eq!(reason(&closed), L::Closed);
        assert_eq!(reason(&closed.context("API TLS handshake")), L::TlsFailed);
    }
}
