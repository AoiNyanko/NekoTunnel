pub mod api;
pub mod approval;
mod common;
mod log_locale;
mod diagnostics;
pub mod ffi;
pub mod host;
pub mod identity;
mod stream_transport {
    pub const MEDIA_DATAGRAM_MAX: usize = 1200;
    pub const MEDIA_PACKET_HEADER: usize = 40;
}
pub mod ipc;
#[path = "../../rustdesk/src/kcp_stream.rs"]
#[allow(dead_code)]
mod kcp_stream;
pub mod legacy;
pub mod mux;
pub mod network;
mod relay;
mod rtc;
mod server_config;
mod transport;

// Keep KCP's congestion control enabled on mobile networks.
fn get_kcp_cc_enabled() -> bool {
    true
}
#[path = "../../rustdesk/src/quic_stream.rs"]
#[allow(dead_code)]
mod quic_stream;
