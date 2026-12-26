// RustDesk QUIC discovery messages (rustdesk/src/common.rs).
use hbb_common::{bail, ResultType};
const PUNCH_PROBE: [u8; 4] = *b"RDP?";
const PUNCH_ACK: [u8; 4] = *b"RDP!";
const PUNCH_PACKET_LEN: usize = 12;

fn punch_packet(tag: &[u8; 4], tid: u64) -> [u8; PUNCH_PACKET_LEN] {
    let mut packet = [0u8; PUNCH_PACKET_LEN];
    packet[..4].copy_from_slice(tag);
    packet[4..].copy_from_slice(&tid.to_le_bytes());
    packet
}

fn punch_tid(packet: &[u8], tag: &[u8; 4]) -> Option<u64> {
    if packet.len() != PUNCH_PACKET_LEN || packet[..4] != tag[..] {
        return None;
    }
    packet[4..].try_into().ok().map(u64::from_le_bytes)
}

// Direct QUIC rides the same punched UDP socket as KCP. The controller sends a hello and the
// listener answers with its one-time certificate fingerprint, then both sides start QUIC. These
// tags never match the probe/ack tags, so an old peer treats them as ordinary non-KCP data and
// falls back safely to the relay.
const PUNCH_QUIC_HELLO: [u8; 4] = *b"RDQ?";
const PUNCH_QUIC_OFFER: [u8; 4] = *b"RDQC";
const PUNCH_QUIC_OFFER_LEN: usize = 4 + 8 + 64;

pub fn quic_hello(tid: u64) -> [u8; PUNCH_PACKET_LEN] {
    punch_packet(&PUNCH_QUIC_HELLO, tid)
}

pub fn quic_hello_tid(packet: &[u8]) -> Option<u64> {
    if packet.len() != PUNCH_PACKET_LEN || packet[..4] != PUNCH_QUIC_HELLO[..] {
        return None;
    }
    packet[4..].try_into().ok().map(u64::from_le_bytes)
}

pub fn quic_offer(tid: u64, fingerprint: &str) -> ResultType<Vec<u8>> {
    if fingerprint.len() != 64 {
        bail!("direct QUIC fingerprint must be 64 hex characters");
    }
    let mut out = Vec::with_capacity(PUNCH_QUIC_OFFER_LEN);
    out.extend_from_slice(&PUNCH_QUIC_OFFER);
    out.extend_from_slice(&tid.to_le_bytes());
    out.extend_from_slice(fingerprint.as_bytes());
    Ok(out)
}

pub fn parse_quic_offer(packet: &[u8]) -> Option<(u64, &str)> {
    if packet.len() != PUNCH_QUIC_OFFER_LEN || packet[..4] != PUNCH_QUIC_OFFER[..] {
        return None;
    }
    let tid = u64::from_le_bytes(packet[4..12].try_into().ok()?);
    let fingerprint = std::str::from_utf8(&packet[12..]).ok()?;
    Some((tid, fingerprint))
}

pub fn probe(tid: u64) -> [u8; 12] {
    punch_packet(&PUNCH_PROBE, tid)
}
pub fn ack(packet: &[u8]) -> Option<[u8; 12]> {
    punch_tid(packet, &PUNCH_PROBE).map(|tid| punch_packet(&PUNCH_ACK, tid))
}
