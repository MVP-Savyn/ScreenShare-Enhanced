//! Native Pure-Rust WebRTC Media Engine powered by `str0m` (Sans-IO) + `wincrypto`.
//!
//! Feeds zero-copy hardware-encoded H.264 Annex-B packets from `LiveGpuStreamer` (NVENC/AMF/QSV)
//! AND shared pure-Rust Opus stereo audio (48 kHz, ~128 kbps) directly over encrypted DTLS/SRTP P2P.
//! Supports:
//! - IPv4 + optional dual-stack global IPv6 direct sockets
//! - Best-effort NAT-PMP / UPnP IGD UDP port mapping
//! - Optional self-hosted RFC 5766 TURN UDP relay (`force_turn_relay` hides host IP)
//! - Adaptive bitrate control from RTCP loss/RTT/BWE + viewer-requested quality caps

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use tokio::sync::mpsc;

#[cfg(windows)]
use socket2::SockRef;
#[cfg(windows)]
use str0m::change::SdpPendingOffer;
#[cfg(windows)]
use str0m::media::{Direction, MediaKind, MediaTime, Mid, Pt};
#[cfg(windows)]
use str0m::net::{Protocol, Receive};
#[cfg(windows)]
use str0m::{Candidate, Event, Input, Output, Rtc};
#[cfg(windows)]
use tokio::net::UdpSocket;

use crate::audio_opus::{EncodedOpusPacket, OpusBroadcaster};
#[cfg(windows)]
use crate::net_nat::{bind_ipv6_socket, try_auto_port_map_udp};
#[cfg(windows)]
use crate::platform::windows::gpu_pipeline::{EncodedVideoPacket, LiveGpuStreamer};
use crate::signaling::SignalingRoom;
use crate::turn_client::{TurnAllocation, TurnConfig};
use crate::utils::detect_lan_ip;

pub enum PeerSignal {
    Answer(String),
    IceCandidate(String),
    Close,
}

#[derive(Debug, Clone, Default)]
pub struct PeerNetStats {
    pub rtt_ms: Option<f64>,
    pub loss_fraction: f32,
    pub bwe_bps: Option<u64>,
}

/// Pure helper: computes target encoder bitrate from host ceiling and measured congestion
/// (RTCP packet loss fraction / TWCC or REMB BWE estimate).
#[cfg(test)]
pub fn compute_adaptive_bitrate_bps(
    host_max_bps: u32,
    current_bps: u32,
    worst_loss: f32,
    lowest_bwe_bps: Option<u64>,
) -> u32 {
    compute_adaptive_bitrate_with_rtt_bps(host_max_bps, current_bps, worst_loss, lowest_bwe_bps, None)
}

/// RTT-aware adaptive bitrate control:
/// - On local/LAN links (`rtt <= 3 ms`), brief burst loss is almost always UDP socket queueing
///   rather than WAN congestion, so avoid crushing bitrate into pixelated soup.
/// - Enforces a sensible quality floor (`max(2 Mbps, 1/3 host_max)`) while still respecting real BWE.
pub fn compute_adaptive_bitrate_with_rtt_bps(
    host_max_bps: u32,
    current_bps: u32,
    worst_loss: f32,
    lowest_bwe_bps: Option<u64>,
    max_rtt_ms: Option<f64>,
) -> u32 {
    let ceiling = host_max_bps.max(800_000);
    let loss_floor = (ceiling / 3).max(2_000_000).min(ceiling);
    let hard_floor = 1_200_000u32.min(ceiling);
    let is_local_link = matches!(max_rtt_ms, Some(rtt) if rtt <= 3.0);

    let mut target = current_bps.clamp(loss_floor, ceiling);
    if is_local_link {
        if worst_loss > 0.08 {
            target = ((target as f32) * 0.92) as u32;
        } else if worst_loss < 0.03 && target < ceiling {
            target = ((target as f32) * 1.18) as u32;
        }
    } else if worst_loss > 0.04 {
        target = ((target as f32) * 0.80) as u32;
    } else if worst_loss > 0.02 {
        target = ((target as f32) * 0.92) as u32;
    } else if worst_loss < 0.01 && target < ceiling {
        target = ((target as f32) * 1.14) as u32;
    }
    target = target.clamp(loss_floor, ceiling);
    if let Some(bwe) = lowest_bwe_bps {
        if bwe > 0 {
            let bwe_u32 = bwe.min(u32::MAX as u64) as u32;
            target = target.min((bwe_u32 as f32 * 0.90) as u32);
        }
    }
    target.clamp(hard_floor, ceiling)
}

#[cfg(windows)]
pub struct MediaRtcHub {
    streamer: tokio::sync::RwLock<Option<Arc<LiveGpuStreamer>>>,
    opus: Arc<OpusBroadcaster>,
    peers: DashMap<String, mpsc::UnboundedSender<PeerSignal>>,
    peer_names: DashMap<String, String>,
    peer_stats: DashMap<String, PeerNetStats>,
    turn_cfg: tokio::sync::RwLock<Option<TurnConfig>>,
    host_max_bitrate_bps: AtomicU32,
    effective_bitrate_bps: AtomicU32,
}

#[cfg(not(windows))]
pub struct MediaRtcHub {
    opus: Arc<OpusBroadcaster>,
    peer_names: DashMap<String, String>,
    peer_stats: DashMap<String, PeerNetStats>,
    turn_cfg: tokio::sync::RwLock<Option<TurnConfig>>,
    host_max_bitrate_bps: AtomicU32,
    effective_bitrate_bps: AtomicU32,
}

#[cfg(not(windows))]
impl MediaRtcHub {
    pub fn new(opus: Arc<OpusBroadcaster>) -> Self {
        Self {
            opus,
            peer_names: DashMap::new(),
            peer_stats: DashMap::new(),
            turn_cfg: tokio::sync::RwLock::new(None),
            host_max_bitrate_bps: AtomicU32::new(10_000_000),
            effective_bitrate_bps: AtomicU32::new(10_000_000),
        }
    }
    pub async fn is_active(&self) -> bool {
        false
    }
    pub fn peer_count(&self) -> usize {
        self.peer_names.len()
    }
    pub fn peer_names(&self) -> Vec<String> {
        self.peer_names.iter().map(|e| e.value().clone()).collect()
    }
    pub fn set_host_max_bitrate_bps(&self, bitrate_bps: u32) {
        self.host_max_bitrate_bps.store(bitrate_bps, Ordering::Relaxed);
        self.effective_bitrate_bps.store(bitrate_bps, Ordering::Relaxed);
    }
    pub fn host_max_bitrate_bps(&self) -> u32 {
        self.host_max_bitrate_bps.load(Ordering::Relaxed)
    }
    pub fn effective_bitrate_bps(&self) -> u32 {
        self.effective_bitrate_bps.load(Ordering::Relaxed)
    }

    pub fn set_effective_bitrate_bps(&self, bitrate_bps: u32) {
        let ceiling = self.host_max_bitrate_bps.load(Ordering::Relaxed).max(800_000);
        self.effective_bitrate_bps.store(bitrate_bps.clamp(800_000, ceiling), Ordering::Relaxed);
    }
    pub async fn set_turn_config(&self, cfg: Option<TurnConfig>) {
        *self.turn_cfg.write().await = cfg;
    }
    pub async fn turn_config(&self) -> Option<TurnConfig> {
        self.turn_cfg.read().await.clone()
    }
    pub fn mark_peer_relay(&self, peer_id: &str, viewer_name: String) {
        self.peer_names.insert(peer_id.to_string(), format!("{viewer_name} (Relay)"));
    }
    pub fn mark_peer_swarm(&self, peer_id: &str, viewer_name: String) {
        self.peer_names.insert(peer_id.to_string(), format!("{viewer_name} (Swarm)"));
    }
    pub fn forward_answer(&self, _peer_id: &str, _sdp: String) -> bool {
        false
    }
    pub fn forward_candidate(&self, _peer_id: &str, _candidate: String) -> bool {
        false
    }
    pub fn remove_peer(&self, peer_id: &str) {
        self.peer_names.remove(peer_id);
        self.peer_stats.remove(peer_id);
    }
    pub fn close_all_peers(&self) {
        self.peer_names.clear();
        self.peer_stats.clear();
    }
    pub async fn spawn_viewer_peer(&self, _peer_id: String, _room: Arc<SignalingRoom>) -> bool {
        false
    }
    pub async fn stop_streamer(&self) {
        let _ = &self.opus;
    }
    pub fn peer_net_summary(&self) -> (Option<f64>, f32) {
        (None, 0.0)
    }
}

#[cfg(windows)]
impl MediaRtcHub {
    pub fn new(opus: Arc<OpusBroadcaster>) -> Self {
        Self {
            streamer: tokio::sync::RwLock::new(None),
            opus,
            peers: DashMap::new(),
            peer_names: DashMap::new(),
            peer_stats: DashMap::new(),
            turn_cfg: tokio::sync::RwLock::new(None),
            host_max_bitrate_bps: AtomicU32::new(10_000_000),
            effective_bitrate_bps: AtomicU32::new(10_000_000),
        }
    }

    pub fn set_host_max_bitrate_bps(&self, bitrate_bps: u32) {
        let clamped = bitrate_bps.max(800_000);
        self.host_max_bitrate_bps.store(clamped, Ordering::Relaxed);
        self.effective_bitrate_bps.store(clamped, Ordering::Relaxed);
    }

    pub fn host_max_bitrate_bps(&self) -> u32 {
        self.host_max_bitrate_bps.load(Ordering::Relaxed)
    }

    pub fn effective_bitrate_bps(&self) -> u32 {
        self.effective_bitrate_bps.load(Ordering::Relaxed)
    }

    pub fn set_effective_bitrate_bps(&self, bitrate_bps: u32) {
        let ceiling = self.host_max_bitrate_bps.load(Ordering::Relaxed).max(800_000);
        self.effective_bitrate_bps.store(bitrate_bps.clamp(800_000, ceiling), Ordering::Relaxed);
    }

    pub async fn set_turn_config(&self, cfg: Option<TurnConfig>) {
        *self.turn_cfg.write().await = cfg;
    }

    pub async fn turn_config(&self) -> Option<TurnConfig> {
        self.turn_cfg.read().await.clone()
    }

    pub async fn set_streamer(&self, s: Option<Arc<LiveGpuStreamer>>) {
        self.close_all_peers();
        if let Some(ref st) = s {
            let (_, _, _, br) = st.config_snapshot();
            self.set_host_max_bitrate_bps(br);
        }
        *self.streamer.write().await = s;
    }

    pub async fn stop_streamer(&self) {
        self.set_streamer(None).await;
    }

    pub async fn streamer(&self) -> Option<Arc<LiveGpuStreamer>> {
        self.streamer.read().await.clone()
    }

    pub async fn is_active(&self) -> bool {
        self.streamer.read().await.is_some()
    }

    pub fn peer_count(&self) -> usize {
        self.peer_names.len()
    }

    pub fn peer_names(&self) -> Vec<String> {
        self.peer_names.iter().map(|e| e.value().clone()).collect()
    }

    pub fn peer_net_summary(&self) -> (Option<f64>, f32) {
        let mut max_rtt: Option<f64> = None;
        let mut max_loss = 0.0f32;
        for entry in self.peer_stats.iter() {
            if let Some(r) = entry.value().rtt_ms {
                max_rtt = Some(max_rtt.map_or(r, |prev| prev.max(r)));
            }
            if entry.value().loss_fraction > max_loss {
                max_loss = entry.value().loss_fraction;
            }
        }
        (max_rtt, max_loss)
    }

    pub async fn recompute_adaptive_bitrate(&self, hbr: u32) {
        let Some(streamer) = self.streamer().await else {
            return;
        };
        let mut worst_loss = 0.0f32;
        let mut lowest_bwe: Option<u64> = None;
        let mut max_rtt: Option<f64> = None;
        for e in self.peer_stats.iter() {
            let st = e.value();
            if st.loss_fraction > worst_loss {
                worst_loss = st.loss_fraction;
            }
            if let Some(r) = st.rtt_ms {
                max_rtt = Some(max_rtt.map_or(r, |prev| prev.max(r)));
            }
            if let Some(b) = st.bwe_bps {
                lowest_bwe = Some(lowest_bwe.map_or(b, |prev| prev.min(b)));
            }
        }
        let current = self.effective_bitrate_bps.load(Ordering::Relaxed);
        let next = compute_adaptive_bitrate_with_rtt_bps(hbr, current, worst_loss, lowest_bwe, max_rtt);
        if next.abs_diff(current) >= 200_000 {
            self.effective_bitrate_bps.store(next, Ordering::Relaxed);
            streamer.set_bitrate_only(next);
            tracing::debug!(
                "[bwe] Adaptive bitrate adjusted {} -> {} kbps (host_max={} loss={:.1}% bwe={:?})",
                current / 1000,
                next / 1000,
                hbr / 1000,
                worst_loss * 100.0,
                lowest_bwe
            );
        }
    }

    /// Switches a viewer from UDP WebRTC to the HTTPS/WSS H.264+Opus relay while keeping them counted.
    pub fn mark_peer_relay(&self, peer_id: &str, viewer_name: String) {
        if let Some((_, tx)) = self.peers.remove(peer_id) {
            let _ = tx.send(PeerSignal::Close);
        }
        self.peer_names.insert(peer_id.to_string(), format!("{viewer_name} (Relay)"));
    }

    /// Registers an overflow viewer receiving media peer-to-peer from another viewer in the swarm tree.
    pub fn mark_peer_swarm(&self, peer_id: &str, viewer_name: String) {
        if let Some((_, tx)) = self.peers.remove(peer_id) {
            let _ = tx.send(PeerSignal::Close);
        }
        self.peer_names.insert(peer_id.to_string(), format!("{viewer_name} (Swarm)"));
    }

    pub fn forward_answer(&self, peer_id: &str, sdp: String) -> bool {
        if let Some(tx) = self.peers.get(peer_id) {
            return tx.send(PeerSignal::Answer(sdp)).is_ok();
        }
        false
    }

    pub fn forward_candidate(&self, peer_id: &str, candidate: String) -> bool {
        if let Some(tx) = self.peers.get(peer_id) {
            return tx.send(PeerSignal::IceCandidate(candidate)).is_ok();
        }
        false
    }

    pub fn remove_peer(&self, peer_id: &str) {
        self.peer_names.remove(peer_id);
        self.peer_stats.remove(peer_id);
        if let Some((_, tx)) = self.peers.remove(peer_id) {
            let _ = tx.send(PeerSignal::Close);
        }
    }

    pub fn close_all_peers(&self) {
        let keys: Vec<String> = self.peers.iter().map(|e| e.key().clone()).collect();
        for k in keys {
            self.remove_peer(&k);
        }
    }

    /// Spawns a native `str0m` WebRTC peer session (H.264 video + Opus audio) and sends an SDP offer.
    pub async fn spawn_viewer_peer(
        self: &Arc<Self>,
        peer_id: String,
        room: Arc<SignalingRoom>,
    ) -> bool {
        let Some(streamer) = self.streamer().await else {
            return false;
        };
        self.remove_peer(&peer_id);

        let viewer_name = room
            .peers
            .get(&peer_id)
            .map(|p| p.meta.name.clone())
            .unwrap_or_else(|| "Espectador".to_string());
        let (sig_tx, sig_rx) = mpsc::unbounded_channel::<PeerSignal>();
        self.peers.insert(peer_id.clone(), sig_tx);
        self.peer_names.insert(peer_id.clone(), viewer_name);
        self.peer_stats.insert(peer_id.clone(), PeerNetStats::default());

        let video_rx = streamer.subscribe();
        let audio_rx = self.opus.subscribe();
        let turn_cfg = self.turn_config().await;
        let hub = Arc::clone(self);
        let peer_id_clone = peer_id.clone();

        tokio::spawn(async move {
            if let Err(err) = run_viewer_peer_loop(
                peer_id_clone.clone(),
                hub,
                room,
                streamer,
                video_rx,
                audio_rx,
                sig_rx,
                turn_cfg,
            )
            .await
            {
                tracing::warn!("[str0m] Viewer peer {peer_id_clone} ended with error: {err}");
            }
        });
        true
    }
}

/// Sends RFC 5389 STUN Binding Requests to multiple servers in parallel to learn our public IP:port fast (~30ms).
#[cfg(windows)]
async fn stun_discover_srflx(socket: &UdpSocket) -> Option<SocketAddr> {
    let stun_hosts = [
        "stun.l.google.com:19302",
        "stun1.l.google.com:19302",
        "stun.cloudflare.com:3478",
    ];
    let mut pending: Vec<([u8; 12], &str)> = Vec::new();
    for host in stun_hosts {
        let Ok(mut addrs) = host.to_socket_addrs() else { continue };
        let Some(target) = addrs.find(|a| a.is_ipv4()) else { continue };

        let mut req = [0u8; 20];
        req[0..2].copy_from_slice(&0x0001u16.to_be_bytes());
        req[2..4].copy_from_slice(&0x0000u16.to_be_bytes());
        req[4..8].copy_from_slice(&0x2112A442u32.to_be_bytes());
        let tx_id: [u8; 12] = rand::random();
        req[8..20].copy_from_slice(&tx_id);

        if socket.send_to(&req, target).await.is_ok() {
            pending.push((tx_id, host));
        }
    }
    if pending.is_empty() {
        tracing::warn!("[str0m] Could not send any STUN discovery requests");
        return None;
    }

    let mut buf = [0u8; 512];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1600);
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
        if n >= 20 {
            if let Some((_, host)) = pending.iter().find(|(id, _)| buf[8..20] == *id) {
                if let Some(addr) = parse_stun_xor_mapped_addr(&buf[..n]) {
                    tracing::info!("[str0m] STUN srflx discovered via {host}: {addr}");
                    return Some(addr);
                }
            }
        }
    }
    tracing::warn!("[str0m] STUN discovery returned no srflx candidate; trying IPv6/TURN/Relay");
    None
}

fn parse_stun_xor_mapped_addr(pkt: &[u8]) -> Option<SocketAddr> {
    if pkt.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([pkt[0], pkt[1]]);
    if msg_type != 0x0101 {
        return None;
    }
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let end = (20 + msg_len).min(pkt.len());
    let mut off = 20;
    while off + 4 <= end {
        let attr_type = u16::from_be_bytes([pkt[off], pkt[off + 1]]);
        let attr_len = u16::from_be_bytes([pkt[off + 2], pkt[off + 3]]) as usize;
        off += 4;
        if off + attr_len > end {
            break;
        }
        if attr_type == 0x0020 && attr_len >= 8 && pkt[off + 1] == 0x01 {
            let port = u16::from_be_bytes([pkt[off + 2], pkt[off + 3]]) ^ 0x2112;
            let cookie = 0x2112A442u32.to_be_bytes();
            let ip = Ipv4Addr::new(
                pkt[off + 4] ^ cookie[0],
                pkt[off + 5] ^ cookie[1],
                pkt[off + 6] ^ cookie[2],
                pkt[off + 7] ^ cookie[3],
            );
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
        off += (attr_len + 3) & !3;
    }
    None
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
async fn run_viewer_peer_loop(
    peer_id: String,
    hub: Arc<MediaRtcHub>,
    room: Arc<SignalingRoom>,
    streamer: Arc<LiveGpuStreamer>,
    mut video_rx: tokio::sync::broadcast::Receiver<EncodedVideoPacket>,
    mut audio_rx: tokio::sync::broadcast::Receiver<EncodedOpusPacket>,
    mut sig_rx: mpsc::UnboundedReceiver<PeerSignal>,
    turn_cfg: Option<TurnConfig>,
) -> Result<(), String> {
    let force_relay = turn_cfg.as_ref().map(|c| c.force_relay && c.is_valid()).unwrap_or(false);

    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("UDP bind failed: {e}"))?;
    // Enlarge OS UDP buffers from Windows' ~64 KB default to 4 MB so IDR/high-motion
    // frame bursts never overflow and trigger false packet loss + ABR collapse.
    {
        let sock_ref = SockRef::from(&socket);
        let _ = sock_ref.set_send_buffer_size(4 * 1024 * 1024);
        let _ = sock_ref.set_recv_buffer_size(4 * 1024 * 1024);
    }
    let local_port = socket.local_addr().map_err(|e| e.to_string())?.port();

    let now_start = Instant::now();
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_h264(true)
        .enable_opus(true, false)
        .set_stats_interval(Some(Duration::from_secs(2)))
        .build(now_start);

    // Optional IPv6 direct P2P socket (crucial for CGNAT IPv4 networks that have public IPv6!)
    let mut ipv6_bundle: Option<(UdpSocket, Ipv6Addr, u16)> = None;
    let mut local_cand_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port);
    let mut srflx_opt: Option<SocketAddr> = None;

    if !force_relay {
        let lan_ipv4 = detect_lan_ip().and_then(|s| s.parse::<Ipv4Addr>().ok());
        if let Some(ip) = lan_ipv4 {
            let addr = SocketAddr::new(IpAddr::V4(ip), local_port);
            if let Ok(cand) = Candidate::host(addr, "udp") {
                rtc.add_local_candidate(cand);
                local_cand_addr = addr;
            }
        }
        if let Ok(lo_cand) = Candidate::host(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port),
            "udp",
        ) {
            rtc.add_local_candidate(lo_cand);
        }

        // Gather STUN srflx, optional NAT-PMP/UPnP mapping, and global IPv6 in parallel!
        let (srflx_res, nat_mapped, v6_res) = tokio::join!(
            stun_discover_srflx(&socket),
            try_auto_port_map_udp(lan_ipv4, local_port),
            bind_ipv6_socket()
        );
        srflx_opt = srflx_res.or(nat_mapped);
        if let Some(srflx) = srflx_opt {
            if let Ok(cand) = Candidate::server_reflexive(srflx, local_cand_addr, "udp") {
                rtc.add_local_candidate(cand);
            }
        }
        if let Some(mapped) = nat_mapped {
            if Some(mapped) != srflx_opt {
                if let Ok(cand) = Candidate::server_reflexive(mapped, local_cand_addr, "udp") {
                    rtc.add_local_candidate(cand);
                }
            }
        }
        if let Some((v6_sock, v6_ip, v6_port)) = v6_res {
            {
                let sock_ref = SockRef::from(&v6_sock);
                let _ = sock_ref.set_send_buffer_size(4 * 1024 * 1024);
                let _ = sock_ref.set_recv_buffer_size(4 * 1024 * 1024);
            }
            let v6_addr = SocketAddr::new(IpAddr::V6(v6_ip), v6_port);
            if let Ok(cand) = Candidate::host(v6_addr, "udp") {
                rtc.add_local_candidate(cand);
                ipv6_bundle = Some((v6_sock, v6_ip, v6_port));
            }
        }
    }

    // Optional self-hosted TURN UDP allocation (traverses symmetric NAT or hides host IP when force_relay=true)
    let mut turn_alloc: Option<TurnAllocation> = None;
    if let Some(ref tc) = turn_cfg {
        if tc.is_valid() {
            match TurnAllocation::allocate(tc).await {
                Ok(alloc) => {
                    let base = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port);
                    if let Ok(rcand) = Candidate::relayed(alloc.relayed_addr, base, "udp") {
                        rtc.add_local_candidate(rcand);
                        turn_alloc = Some(alloc);
                    }
                }
                Err(e) => {
                    tracing::warn!("[turn] Failed allocating TURN for {peer_id}: {e}");
                    if force_relay {
                        return Err(format!("forceTurnRelay active but TURN failed: {e}"));
                    }
                }
            }
        }
    }

    // Add SendOnly H.264 video + SendOnly Opus audio tracks
    let mut api = rtc.sdp_api();
    let video_mid: Mid = api.add_media(
        MediaKind::Video,
        Direction::SendOnly,
        Some("sse-stream".to_string()),
        Some("sse-video".to_string()),
        None,
    );
    let audio_mid: Mid = api.add_media(
        MediaKind::Audio,
        Direction::SendOnly,
        Some("sse-stream".to_string()),
        Some("sse-audio".to_string()),
        None,
    );
    let (offer, pending): (str0m::change::SdpOffer, SdpPendingOffer) = api
        .apply()
        .ok_or("str0m failed to generate initial SDP offer")?;
    let mut pending_opt = Some(pending);

    let offer_sdp = offer.to_sdp_string();
    let cand_lines = offer_sdp.lines().filter(|l| l.starts_with("a=candidate:")).count();
    tracing::info!(
        "[str0m] Sending offer to {peer_id} (H264+Opus, local={local_cand_addr}, srflx={:?}, ipv6={}, turn={}, force_relay={force_relay}, cand_lines={cand_lines})",
        srflx_opt,
        ipv6_bundle.is_some(),
        turn_alloc.is_some()
    );

    let offer_msg = serde_json::json!({
        "type": "offer",
        "from": "native-gpu",
        "to": peer_id,
        "sdp": {
            "type": "offer",
            "sdp": offer_sdp
        }
    })
    .to_string();
    room.send_to(&peer_id, offer_msg);

    let mut connected = false;
    let mut disconnected_at: Option<Instant> = None;
    let mut h264_pt: Option<Pt> = None;
    let mut opus_pt: Option<Pt> = None;
    let mut waited_for_keyframe = false;
    let mut last_kf_req = Instant::now() - Duration::from_secs(5);
    let mut first_v_pts_us: Option<u64> = None;
    let mut last_v_rel_us: Option<u64> = None;
    let mut first_a_pts_us: Option<u64> = None;
    let mut last_a_rel_us: Option<u64> = None;
    let mut udp_buf = vec![0u8; 2048];
    let mut udp6_buf = vec![0u8; 2048];
    let mut turn_buf = vec![0u8; 2048];
    let mut next_timeout: Instant;

    loop {
        if let Some(ref mut alloc) = turn_alloc {
            alloc.maybe_refresh().await;
        }

        // 1. Poll all outputs from str0m
        loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    next_timeout = t;
                    break;
                }
                Ok(Output::Transmit(t)) => {
                    if let Some(ref mut alloc) = turn_alloc {
                        if t.source == alloc.relayed_addr {
                            alloc.send_relayed(t.destination, &t.contents).await;
                            continue;
                        }
                    }
                    if t.destination.is_ipv6() {
                        if let Some((ref v6_sock, _, _)) = ipv6_bundle {
                            let _ = v6_sock.send_to(&t.contents, t.destination).await;
                        }
                    } else if !force_relay {
                        let _ = socket.send_to(&t.contents, t.destination).await;
                    }
                }
                Ok(Output::Event(ev)) => match ev {
                    Event::Connected => {
                        connected = true;
                        waited_for_keyframe = false;
                        if let Some(writer) = rtc.writer(video_mid) {
                            for p in writer.payload_params() {
                                if p.spec().codec == str0m::format::Codec::H264 {
                                    h264_pt = Some(p.pt());
                                    break;
                                }
                            }
                        }
                        if let Some(writer) = rtc.writer(audio_mid) {
                            for p in writer.payload_params() {
                                if p.spec().codec == str0m::format::Codec::Opus {
                                    opus_pt = Some(p.pt());
                                    break;
                                }
                            }
                        }
                        streamer.request_keyframe();
                        tracing::info!(
                            "[str0m] Viewer {peer_id} CONNECTED (H264 pt={:?}, Opus pt={:?})",
                            h264_pt,
                            opus_pt
                        );
                    }
                    Event::KeyframeRequest(_) => {
                        // Throttle PLI-triggered IDRs (750 ms cooldown) so transient burst loss
                        // cannot spiral into a keyframe storm that starves static screen text.
                        if last_kf_req.elapsed() >= Duration::from_millis(750) {
                            last_kf_req = Instant::now();
                            streamer.request_keyframe();
                        }
                    }
                    Event::MediaEgressStats(st) if st.mid == video_mid => {
                        if let Some(mut entry) = hub.peer_stats.get_mut(&peer_id) {
                            if let Some(r) = st.rtt {
                                entry.rtt_ms = Some(r.as_secs_f64() * 1000.0);
                            }
                            if let Some(loss) = st.loss {
                                entry.loss_fraction = loss;
                            }
                        }
                        let hbr = hub.host_max_bitrate_bps();
                        hub.recompute_adaptive_bitrate(hbr).await;
                    }
                    Event::PeerStats(ps) => {
                        if let Some(mut entry) = hub.peer_stats.get_mut(&peer_id) {
                            if let Some(r) = ps.rtt {
                                entry.rtt_ms = Some(r.as_secs_f64() * 1000.0);
                            }
                            if let Some(loss) = ps.egress_loss_fraction {
                                entry.loss_fraction = loss;
                            }
                            if let Some(bwe) = ps.bwe_tx {
                                entry.bwe_bps = Some(bwe.as_u64());
                            }
                        }
                    }
                    Event::EgressBitrateEstimate(bwe_kind) => {
                        let bps = match bwe_kind {
                            str0m::bwe::BweKind::Twcc { estimate, .. } => estimate.as_u64(),
                            str0m::bwe::BweKind::Remb { estimate, .. } => estimate.as_u64(),
                            _ => 0,
                        };
                        if bps > 0 {
                            if let Some(mut entry) = hub.peer_stats.get_mut(&peer_id) {
                                entry.bwe_bps = Some(bps);
                            }
                        }
                    }
                    Event::IceConnectionStateChange(st) => {
                        tracing::info!("[str0m] Viewer {peer_id} ICE state -> {:?}", st);
                        match st {
                            str0m::IceConnectionState::Connected
                            | str0m::IceConnectionState::Completed => {
                                disconnected_at = None;
                            }
                            str0m::IceConnectionState::Disconnected => {
                                if connected && disconnected_at.is_none() {
                                    disconnected_at = Some(Instant::now());
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                },
                Err(e) => {
                    return Err(format!("str0m poll_output error: {e}"));
                }
            }
        }

        if let Some(dt) = disconnected_at {
            if dt.elapsed() > Duration::from_secs(12) {
                tracing::info!("[str0m] Viewer {peer_id} stayed disconnected >12s; closing");
                return Ok(());
            }
        }

        let now = Instant::now();
        if now >= next_timeout {
            let _ = rtc.handle_input(Input::Timeout(now));
            continue;
        }
        let sleep_dur = next_timeout.saturating_duration_since(now).min(Duration::from_millis(25));

        tokio::select! {
            biased;
            _ = tokio::time::sleep(sleep_dur) => {
                let _ = rtc.handle_input(Input::Timeout(Instant::now()));
            }
            sig = sig_rx.recv() => {
                match sig {
                    Some(PeerSignal::Answer(sdp_str)) => {
                        if let Some(pending) = pending_opt.take() {
                            match str0m::change::SdpAnswer::from_sdp_string(&sdp_str) {
                                Ok(ans) => {
                                    if let Err(e) = rtc.sdp_api().accept_answer(pending, ans) {
                                        tracing::warn!("[str0m] accept_answer failed for {peer_id}: {e}");
                                    } else {
                                        tracing::info!("[str0m] Accepted SDP answer from {peer_id}");
                                        let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                                    }
                                }
                                Err(e) => {
                                    tracing::warn!("[str0m] Invalid SDP answer from {peer_id}: {e}");
                                }
                            }
                        }
                    }
                    Some(PeerSignal::IceCandidate(cand_str)) => {
                        let trimmed = cand_str.trim();
                        let normalized = trimmed.strip_prefix("a=").unwrap_or(trimmed);
                        match Candidate::from_sdp_string(normalized) {
                            Ok(c) => {
                                rtc.add_remote_candidate(c);
                                let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                            }
                            Err(e) => {
                                tracing::debug!("[str0m] Ignored remote candidate ({e}): {normalized}");
                            }
                        }
                    }
                    Some(PeerSignal::Close) | None => {
                        return Ok(());
                    }
                }
            }
            recv_res = socket.recv_from(&mut udp_buf), if !force_relay => {
                if let Ok((n, src)) = recv_res {
                    let dst = if src.ip().is_loopback() {
                        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port)
                    } else {
                        SocketAddr::new(local_cand_addr.ip(), local_port)
                    };
                    if let Ok(contents) = udp_buf[..n].try_into() {
                        let _ = rtc.handle_input(Input::Receive(
                            Instant::now(),
                            Receive { proto: Protocol::Udp, source: src, destination: dst, contents },
                        ));
                    }
                }
            }
            recv6_res = async {
                match ipv6_bundle {
                    Some((ref v6_sock, v6_ip, v6_port)) => {
                        let r = v6_sock.recv_from(&mut udp6_buf).await;
                        (r, v6_ip, v6_port)
                    }
                    None => std::future::pending().await,
                }
            }, if ipv6_bundle.is_some() => {
                if let (Ok((n, src)), v6_ip, v6_port) = recv6_res {
                    let dst = SocketAddr::new(IpAddr::V6(v6_ip), v6_port);
                    if let Ok(contents) = udp6_buf[..n].try_into() {
                        let _ = rtc.handle_input(Input::Receive(
                            Instant::now(),
                            Receive { proto: Protocol::Udp, source: src, destination: dst, contents },
                        ));
                    }
                }
            }
            turn_res = async {
                match turn_alloc {
                    Some(ref mut alloc) => {
                        let relayed = alloc.relayed_addr;
                        let r = alloc.socket.recv_from(&mut turn_buf).await;
                        (r, relayed)
                    }
                    None => std::future::pending().await,
                }
            }, if turn_alloc.is_some() => {
                if let (Ok((n, _)), relayed_addr) = turn_res {
                    if let Some((peer_src, payload)) = TurnAllocation::parse_data_indication(&turn_buf[..n]) {
                        if let Ok(contents) = payload.try_into() {
                            let _ = rtc.handle_input(Input::Receive(
                                Instant::now(),
                                Receive {
                                    proto: Protocol::Udp,
                                    source: peer_src,
                                    destination: relayed_addr,
                                    contents,
                                },
                            ));
                        }
                    }
                }
            }
            a_res = audio_rx.recv(), if connected && opus_pt.is_some() => {
                if let Ok(opkt) = a_res {
                    let Some(apt) = opus_pt else { continue };
                    let base = *first_a_pts_us.get_or_insert(opkt.pts_us);
                    let mut rel_us = opkt.pts_us.saturating_sub(base);
                    if let Some(prev) = last_a_rel_us {
                        if rel_us <= prev {
                            rel_us = prev.saturating_add(20_000);
                        }
                    }
                    last_a_rel_us = Some(rel_us);
                    let mtime = MediaTime::from_micros(rel_us);
                    if let Some(writer) = rtc.writer(audio_mid) {
                        let _ = writer.write(apt, Instant::now(), mtime, opkt.data.as_ref().to_vec());
                    }
                }
            }
            pkt_res = video_rx.recv(), if connected => {
                let pkt = match pkt_res {
                    Ok(p) => p,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!("[str0m] Viewer {peer_id} lagged {skipped} frames; requesting IDR");
                        waited_for_keyframe = false;
                        streamer.request_keyframe();
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Ok(());
                    }
                };
                if !waited_for_keyframe {
                    if !pkt.is_keyframe {
                        streamer.request_keyframe();
                        continue;
                    }
                    waited_for_keyframe = true;
                }
                let Some(pt) = h264_pt else { continue };
                let base = *first_v_pts_us.get_or_insert(pkt.pts_us);
                let mut rel_us = pkt.pts_us.saturating_sub(base);
                if let Some(prev) = last_v_rel_us {
                    if rel_us <= prev {
                        rel_us = prev.saturating_add(1000);
                    }
                }
                last_v_rel_us = Some(rel_us);
                let media_time = MediaTime::from_micros(rel_us);
                if let Some(writer) = rtc.writer(video_mid) {
                    if let Err(e) = writer.write(pt, Instant::now(), media_time, pkt.data) {
                        tracing::debug!("[str0m] video write skipped: {e}");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod common_tests {
    use super::*;

    #[test]
    fn adaptive_bitrate_responds_to_loss_and_bwe() {
        // Heavy packet loss (>4%) backs off by 20%
        let b1 = compute_adaptive_bitrate_bps(10_000_000, 10_000_000, 0.08, None);
        assert_eq!(b1, 8_000_000);

        // Low loss ramps back up smoothly toward host ceiling
        let b2 = compute_adaptive_bitrate_bps(10_000_000, 5_000_000, 0.0, None);
        assert!(b2 > 5_000_000 && b2 <= 10_000_000);

        // BWE ceiling pulls bitrate down to 90%
        let b3 = compute_adaptive_bitrate_bps(10_000_000, 10_000_000, 0.0, Some(3_000_000));
        assert_eq!(b3, 2_700_000);

        // Local/LAN (rtt <= 3ms) ignores transient UDP burst loss <= 8% and keeps quality sharp
        let b4 = compute_adaptive_bitrate_with_rtt_bps(12_000_000, 12_000_000, 0.06, None, Some(1.0));
        assert_eq!(b4, 12_000_000);

        // Local/LAN recovers quickly once loss clears
        let b5 = compute_adaptive_bitrate_with_rtt_bps(12_000_000, 8_000_000, 0.01, None, Some(1.0));
        assert!(b5 > 9_000_000 && b5 <= 12_000_000);
    }
}
