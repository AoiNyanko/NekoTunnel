//! WebRTC data-only path. Reuse the rendezvous SDP fields with a gathered
//! offer/answer. The only STUN service is the configured HBBS. This session
//! never consults the RustDesk GUI's global ICE cache or public defaults.
use crate::identity::Config;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use hbb_common::tcp::FramedStream as Wire;
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    time::timeout,
};
use webrtc::{
    api::{setting_engine::SettingEngine, APIBuilder},
    data_channel::RTCDataChannel,
    ice::{mdns::MulticastDnsMode, network_type::NetworkType},
    ice_transport::ice_server::RTCIceServer,
    peer_connection::{
        configuration::RTCConfiguration,
        sdp::{sdp_type::RTCSdpType, session_description::RTCSessionDescription},
        RTCPeerConnection,
    },
    stats::StatsReportType,
};

const LABEL: &str = "nekotunnel/1";
const PREFIX: &str = "webrtc://";

pub(crate) struct Peer(Arc<RTCPeerConnection>);
impl Drop for Peer {
    fn drop(&mut self) {
        // This also runs when a dial is cancelled during ICE gathering or
        // negotiation. Do not retain the PC in any of its own callbacks.
        let pc = self.0.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = pc.close().await;
            });
        }
    }
}
pub(crate) type Open = oneshot::Receiver<Arc<RTCDataChannel>>;

fn when_open(dc: &Arc<RTCDataChannel>, tx: oneshot::Sender<Arc<RTCDataChannel>>) {
    let weak = Arc::downgrade(dc);
    dc.on_open(Box::new(move || {
        Box::pin(async move {
            if let Some(dc) = weak.upgrade() {
                let _ = tx.send(dc);
            }
        })
    }));
}
fn decode(s: &str, kind: RTCSdpType) -> Result<RTCSessionDescription> {
    ensure!(s.len() <= 48 * 1024, "too large SDP");
    let wire = s.strip_prefix(PREFIX).context("no WebRTC endpoint")?;
    let data = STANDARD.decode(wire)?;
    let description: RTCSessionDescription = serde_json::from_slice(&data)?;
    ensure!(description.sdp_type == kind, "unexpected SDP type");
    ensure!(
        description
            .sdp
            .lines()
            .filter(|l| l.starts_with("m="))
            .count()
            == 1
            && description
                .sdp
                .lines()
                .any(|l| l.starts_with("m=application ")),
        "expected one data channel section"
    );
    Ok(description)
}

impl Peer {
    pub(crate) async fn new(c: &Config) -> Result<Self> {
        let mut settings = SettingEngine::default();
        settings.detach_data_channels();
        settings.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
        let families = if c.ip_family == "ipv6" {
            vec![NetworkType::Udp6, NetworkType::Udp4]
        } else {
            vec![NetworkType::Udp4, NetworkType::Udp6]
        };
        settings.set_network_types(families);
        #[cfg(test)]
        settings.set_include_loopback_candidate(true);
        let api = APIBuilder::new().with_setting_engine(settings).build();
        // A host-only path is useful when an older HBBS has no STUN support.
        let ice_servers = vec![RTCIceServer {
            urls: vec![format!("stun:{}", c.server)],
            ..Default::default()
        }];
        Ok(Self(Arc::new(
            api.new_peer_connection(RTCConfiguration {
                ice_servers,
                ..Default::default()
            })
            .await?,
        )))
    }

    async fn gather(&self, description: RTCSessionDescription) -> Result<String> {
        let mut done = self.0.gathering_complete_promise().await;
        self.0.set_local_description(description).await?;
        // Include all candidates already discovered if the STUN request is
        // delayed. Never block the ordinary HBBR fallback on ICE retries.
        let _ = timeout(Duration::from_millis(900), done.recv()).await;
        let sdp = self
            .0
            .local_description()
            .await
            .context("missing local SDP")?;
        let endpoint = format!("{PREFIX}{}", STANDARD.encode(serde_json::to_vec(&sdp)?));
        ensure!(endpoint.len() <= 48 * 1024, "too large local SDP");
        Ok(endpoint)
    }

    pub(crate) async fn offer(&self) -> Result<(String, Open)> {
        let (tx, rx) = oneshot::channel();
        let dc = self.0.create_data_channel(LABEL, None).await?;
        when_open(&dc, tx);
        let offer = self.gather(self.0.create_offer(None).await?).await?;
        Ok((offer, rx))
    }
    pub(crate) async fn answer(&self, sdp: &str) -> Result<(String, Open)> {
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        self.0.on_data_channel(Box::new(move |dc| {
            let one = if dc.label() == LABEL && dc.ordered() {
                tx.take()
            } else {
                None
            };
            Box::pin(async move {
                if let Some(tx) = one {
                    when_open(&dc, tx)
                } else {
                    let _ = dc.close().await;
                }
            })
        }));
        self.0
            .set_remote_description(decode(sdp, RTCSdpType::Offer)?)
            .await?;
        let answer = self.gather(self.0.create_answer(None).await?).await?;
        Ok((answer, rx))
    }
    pub(crate) async fn accept_answer(&self, sdp: &str) -> Result<()> {
        self.0
            .set_remote_description(decode(sdp, RTCSdpType::Answer)?)
            .await?;
        Ok(())
    }
    async fn local_addr(&self) -> Option<SocketAddr> {
        let stats = self.0.get_stats().await;
        stats.reports.values().find_map(|value| {
            let StatsReportType::CandidatePair(pair) = value else {
                return None;
            };
            if !pair.nominated {
                return None;
            }
            let StatsReportType::LocalCandidate(candidate) =
                stats.reports.get(&pair.local_candidate_id)?
            else {
                return None;
            };
            Some(SocketAddr::new(candidate.ip.parse().ok()?, candidate.port))
        })
    }
    pub(crate) async fn connected(self, rx: Open) -> Result<Wire> {
        let dc = timeout(Duration::from_secs(6), rx)
            .await
            .context("ICE timeout")??;
        let data = dc.detach().await?;
        let local = self.local_addr().await.unwrap_or(([0, 0, 0, 0], 0).into());
        let (application, pump) = tokio::io::duplex(256 * 1024);
        let (mut reader, mut writer) = tokio::io::split(pump);
        tokio::spawn(async move {
            let _guard = self;
            let upstream = async {
                // Ordered reliable messages are fragments of the framed byte
                // stream. A maximum-sized encrypted frame spans multiple SCTP
                // messages and must never be truncated to one fragment.
                let mut buf = [0; 16384];
                loop {
                    let n = reader.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    let written = timeout(
                        Duration::from_secs(15),
                        data.write(&Bytes::copy_from_slice(&buf[..n])),
                    )
                    .await??;
                    ensure!(written == n, "short WebRTC write");
                }
                Ok::<_, anyhow::Error>(())
            };
            let downstream = async {
                let mut buf = vec![0; 65536];
                loop {
                    let n = data.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    writer.write_all(&buf[..n]).await?;
                }
                Ok::<_, anyhow::Error>(())
            };
            tokio::select! { _=upstream=>{}, _=downstream=>{} }
        });
        Ok(Wire::from(application, local))
    }
}
