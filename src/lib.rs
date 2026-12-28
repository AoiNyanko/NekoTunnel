pub mod api;
pub mod approval;
mod common;
pub mod ffi;
pub mod host;
pub mod identity;
mod stream_transport {
    pub const MEDIA_DATAGRAM_MAX: usize = 1200;
    pub const MEDIA_PACKET_HEADER: usize = 40;
}
pub mod ipc;
pub mod legacy;
pub mod mux;
pub mod network;
mod server_config;
#[path = "../../rustdesk/src/quic_stream.rs"]
#[allow(dead_code)]
mod quic_stream;
