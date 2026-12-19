//! Phase 3 Native Pure-Rust WebRTC Media Engine powered by `str0m` (Sans-IO) + `wincrypto`.
//!
//! Feeds zero-copy hardware-encoded H.264 Annex-B packets from `LiveGpuStreamer` (NVENC/AMF/QSV)
//! directly to browser viewers over encrypted DTLS/SRTP UDP P2P — zero video CPU inside Discord.exe!

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use tokio::sync::mpsc;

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

#[cfg(windows)]
use crate::platform::windows::gpu_pipeline::{EncodedVideoPacket, LiveGpuStreamer};
use crate::signaling::SignalingRoom;
use crate::utils::detect_lan_ip;

pub enum PeerSignal {
    Answer(String),
    IceCandidate(String),
    Close,
}

#[cfg(windows)]
pub struct MediaRtcHub {
    streamer: tokio::sync::RwLock<Option<Arc<LiveGpuStreamer>>>,
    peers: DashMap<String, mpsc::UnboundedSender<PeerSignal>>,
    peer_names: DashMap<String, String>,
}

#[cfg(not(windows))]
pub struct MediaRtcHub {
    peer_names: DashMap<String, String>,
}

#[cfg(not(windows))]
impl MediaRtcHub {
    pub fn new() -> Self {
        Self {
            peer_names: DashMap::new(),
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
    }
    pub fn close_all_peers(&self) {
        self.peer_names.clear();
    }
    pub async fn spawn_viewer_peer(&self, _peer_id: String, _room: Arc<SignalingRoom>) -> bool {
        false
    }
    pub async fn stop_streamer(&self) {}
}

#[cfg(windows)]
impl MediaRtcHub {
    pub fn new() -> Self {
        Self {
            streamer: tokio::sync::RwLock::new(None),
            peers: DashMap::new(),
            peer_names: DashMap::new(),
        }
    }

    pub async fn set_streamer(&self, s: Option<Arc<LiveGpuStreamer>>) {
        self.close_all_peers();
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

    /// Switches a viewer from UDP WebRTC to the HTTPS/WSS H.264 relay while keeping them counted!
    pub fn mark_peer_relay(&self, peer_id: &str, viewer_name: String) {
        if let Some((_, tx)) = self.peers.remove(peer_id) {
            let _ = tx.send(PeerSignal::Close);
        }
        self.peer_names.insert(peer_id.to_string(), format!("{viewer_name} (Relay)"));
    }

    /// Registers an overflow viewer receiving media peer-to-peer from another viewer in the swarm tree!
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

    /// Spawns a native `str0m` WebRTC peer session for a joining viewer and sends it an H.264 SDP offer.
    pub async fn spawn_viewer_peer(
        &self,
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

        let video_rx = streamer.subscribe();
        let peer_id_clone = peer_id.clone();

        tokio::spawn(async move {
            if let Err(err) =
                run_viewer_peer_loop(peer_id_clone.clone(), room, streamer, video_rx, sig_rx).await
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
        req[0..2].copy_from_slice(&0x0001u16.to_be_bytes()); // Binding Request
        req[2..4].copy_from_slice(&0x0000u16.to_be_bytes()); // Length = 0
        req[4..8].copy_from_slice(&0x2112A442u32.to_be_bytes()); // Magic cookie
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
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1800);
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
    tracing::warn!("[str0m] STUN discovery returned no srflx candidate; remote P2P may fail!");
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
        // XOR-MAPPED-ADDRESS (0x0020) for IPv4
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
        // 4-byte padded attribute alignment
        off += (attr_len + 3) & !3;
    }
    None
}

#[cfg(windows)]
async fn run_viewer_peer_loop(
    peer_id: String,
    room: Arc<SignalingRoom>,
    streamer: Arc<LiveGpuStreamer>,
    mut video_rx: tokio::sync::broadcast::Receiver<EncodedVideoPacket>,
    mut sig_rx: mpsc::UnboundedReceiver<PeerSignal>,
) -> Result<(), String> {
    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("UDP bind failed: {e}"))?;
    let local_port = socket.local_addr().map_err(|e| e.to_string())?.port();

    let now_start = Instant::now();
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_h264(true)
        .build(now_start);

    // Add host candidate(s): LAN IPv4 (preferred for LAN/same-PC) + loopback fallback
    let mut local_cand_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port);
    if let Some(lan_str) = detect_lan_ip() {
        if let Ok(ip) = lan_str.parse::<Ipv4Addr>() {
            let addr = SocketAddr::new(IpAddr::V4(ip), local_port);
            if let Ok(cand) = Candidate::host(addr, "udp") {
                rtc.add_local_candidate(cand);
                local_cand_addr = addr;
            }
        }
    }
    if let Ok(lo_cand) = Candidate::host(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port),
        "udp",
    ) {
        rtc.add_local_candidate(lo_cand);
    }

    // Gather STUN server-reflexive candidate so remote friends connect directly P2P over UDP!
    let srflx_opt = stun_discover_srflx(&socket).await;
    if let Some(srflx) = srflx_opt {
        match Candidate::server_reflexive(srflx, local_cand_addr, "udp") {
            Ok(cand) => {
                rtc.add_local_candidate(cand);
            }
            Err(e) => {
                tracing::warn!("[str0m] Failed creating srflx candidate ({srflx}): {e}");
            }
        }
    }

    // Add a single SendOnly H.264 video media track
    let mut api = rtc.sdp_api();
    let mid: Mid = api.add_media(
        MediaKind::Video,
        Direction::SendOnly,
        Some("sse-stream".to_string()),
        Some("sse-video".to_string()),
        None,
    );
    let (offer, pending): (str0m::change::SdpOffer, SdpPendingOffer) = api
        .apply()
        .ok_or("str0m failed to generate initial SDP offer")?;
    let mut pending_opt = Some(pending);

    let offer_sdp = offer.to_sdp_string();
    let cand_lines = offer_sdp.lines().filter(|l| l.starts_with("a=candidate:")).count();
    tracing::info!(
        "[str0m] Sending offer to {peer_id} (local={local_cand_addr}, srflx={:?}, cand_lines={cand_lines})",
        srflx_opt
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
    let mut waited_for_keyframe = false;
    let mut first_pts_us: Option<u64> = None;
    let mut last_rel_us: Option<u64> = None;
    let mut udp_buf = vec![0u8; 2048];
    let mut next_timeout: Instant;

    loop {
        // 1. Poll all outputs from str0m
        loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    next_timeout = t;
                    break;
                }
                Ok(Output::Transmit(t)) => {
                    let _ = socket.send_to(&t.contents, t.destination).await;
                }
                Ok(Output::Event(ev)) => match ev {
                    Event::Connected => {
                        connected = true;
                        waited_for_keyframe = false;
                        // Determine negotiated H.264 payload type once connected
                        if let Some(writer) = rtc.writer(mid) {
                            for p in writer.payload_params() {
                                if p.spec().codec == str0m::format::Codec::H264 {
                                    h264_pt = Some(p.pt());
                                    break;
                                }
                            }
                        }
                        streamer.request_keyframe();
                        tracing::info!(
                            "[str0m] Viewer {peer_id} CONNECTED (NVENC H.264 pt={:?})",
                            h264_pt
                        );
                    }
                    Event::KeyframeRequest(_) => {
                        streamer.request_keyframe();
                    }
                    Event::IceConnectionStateChange(st) => {
                        tracing::info!("[str0m] Viewer {peer_id} ICE state -> {:?}", st);
                        match st {
                            str0m::IceConnectionState::Connected
                            | str0m::IceConnectionState::Completed => {
                                disconnected_at = None;
                            }
                            str0m::IceConnectionState::Disconnected => {
                                // Do NOT kill the peer on a transient Disconnected before/during checks!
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

        // 2. Drive timeout, UDP packets, signaling messages, and live NVENC H.264 frames.
        // CRITICAL: guard `video_rx.recv()` with `if connected` so 60–120 FPS frames NEVER starve
        // str0m's ICE/STUN/DTLS handshake timers while connecting!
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
                                tracing::info!("[str0m] Added remote candidate for {peer_id}: {normalized}");
                                rtc.add_remote_candidate(c);
                                let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                            }
                            Err(e) => {
                                tracing::debug!("[str0m] Ignored remote candidate from {peer_id} ({e}): {normalized}");
                            }
                        }
                    }
                    Some(PeerSignal::Close) | None => {
                        return Ok(());
                    }
                }
            }
            recv_res = socket.recv_from(&mut udp_buf) => {
                if let Ok((n, src)) = recv_res {
                    let dst = if src.ip().is_loopback() {
                        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port)
                    } else {
                        SocketAddr::new(local_cand_addr.ip(), local_port)
                    };
                    if let Ok(contents) = udp_buf[..n].try_into() {
                        let _ = rtc.handle_input(Input::Receive(
                            Instant::now(),
                            Receive {
                                proto: Protocol::Udp,
                                source: src,
                                destination: dst,
                                contents,
                            },
                        ));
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
                let base = *first_pts_us.get_or_insert(pkt.pts_us);
                let mut rel_us = pkt.pts_us.saturating_sub(base);
                if let Some(prev) = last_rel_us {
                    if rel_us <= prev {
                        rel_us = prev.saturating_add(1000);
                    }
                }
                last_rel_us = Some(rel_us);
                let media_time = MediaTime::from_micros(rel_us);
                if let Some(writer) = rtc.writer(mid) {
                    if let Err(e) = writer.write(pt, Instant::now(), media_time, pkt.data) {
                        tracing::debug!("[str0m] video write skipped: {e}");
                    }
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn str0m_offer_contains_srflx_and_parses_browser_candidates() {
        let mut rtc = Rtc::builder().clear_codecs().enable_h264(true).build(Instant::now());
        let lan: SocketAddr = "192.168.68.69:50000".parse().unwrap();
        let pub_addr: SocketAddr = "79.117.221.187:50000".parse().unwrap();
        rtc.add_local_candidate(Candidate::host(lan, "udp").unwrap());
        rtc.add_local_candidate(Candidate::server_reflexive(pub_addr, lan, "udp").unwrap());
        let mut api = rtc.sdp_api();
        api.add_media(MediaKind::Video, Direction::SendOnly, Some("sse-stream".into()), Some("sse-video".into()), None);
        let (offer, _) = api.apply().unwrap();
        let sdp = offer.to_sdp_string();
        assert!(sdp.contains("typ host"), "offer missing host candidate: {sdp}");
        assert!(sdp.contains("typ srflx"), "offer missing srflx candidate: {sdp}");

        let sample = "candidate:842163049 1 udp 1686052607 83.40.12.34 54321 typ srflx raddr 192.168.1.5 rport 54321 generation 0 ufrag abcd network-id 1 network-cost 10";
        assert!(Candidate::from_sdp_string(sample).is_ok());

        // Verify str0m ACTUALLY generates outbound STUN connectivity checks to the remote srflx address!
        let mut rtc1 = Rtc::builder().clear_codecs().enable_h264(true).build(Instant::now());
        rtc1.add_local_candidate(Candidate::host(lan, "udp").unwrap());
        rtc1.add_local_candidate(Candidate::server_reflexive(pub_addr, lan, "udp").unwrap());
        let mut api1 = rtc1.sdp_api();
        api1.add_media(MediaKind::Video, Direction::SendOnly, Some("sse-stream".into()), Some("sse-video".into()), None);
        let (off1, pending1) = api1.apply().unwrap();

        let mut ans_rtc = Rtc::builder().clear_codecs().enable_h264(true).build(Instant::now());
        let rem_lan: SocketAddr = "192.168.1.5:54321".parse().unwrap();
        let rem_pub: SocketAddr = "83.40.12.34:54321".parse().unwrap();
        ans_rtc.add_local_candidate(Candidate::host(rem_lan, "udp").unwrap());
        ans_rtc.add_local_candidate(Candidate::server_reflexive(rem_pub, rem_lan, "udp").unwrap());
        let ans = ans_rtc.sdp_api().accept_offer(off1).unwrap();
        let ans_sdp = ans.to_sdp_string();
        let ans_ufrag = ans_sdp
            .lines()
            .find_map(|l| l.strip_prefix("a=ice-ufrag:"))
            .unwrap()
            .to_string();
        println!("ANS SDP:\n{ans_sdp}");
        rtc1.sdp_api().accept_answer(pending1, ans).unwrap();

        // Also test trickled candidate with matching ufrag and without ufrag
        let trickle = format!(
            "candidate:842163049 1 udp 1686052607 83.40.12.35 54322 typ srflx raddr 192.168.1.5 rport 54322 generation 0 ufrag {ans_ufrag} network-id 1 network-cost 10"
        );
        rtc1.add_remote_candidate(Candidate::from_sdp_string(&trickle).unwrap());
        let mut now_t = Instant::now();
        let _ = rtc1.handle_input(Input::Timeout(now_t));

        let mut dests = Vec::new();
        for _tick in 0..8 {
            let mut next_t = None;
            for _ in 0..16 {
                match rtc1.poll_output() {
                    Ok(Output::Transmit(t)) => {
                        println!("TX {} -> {}", t.source, t.destination);
                        dests.push((t.source, t.destination));
                    }
                    Ok(Output::Event(ev)) => {
                        println!("EV {:?}", ev);
                    }
                    Ok(Output::Timeout(t)) => {
                        next_t = Some(t);
                        break;
                    }
                    Err(e) => panic!("poll error: {e}"),
                }
            }
            if dests.iter().any(|(_, d)| *d == rem_pub || *d == "83.40.12.35:54322".parse::<SocketAddr>().unwrap()) {
                break;
            }
            now_t = next_t.unwrap_or(now_t + Duration::from_millis(50)).max(now_t + Duration::from_millis(20));
            let _ = rtc1.handle_input(Input::Timeout(now_t));
        }
        assert!(
            dests.iter().any(|(_, d)| *d == rem_pub || *d == "83.40.12.35:54322".parse::<SocketAddr>().unwrap()),
            "str0m did NOT transmit a STUN check to remote srflx! got: {dests:?}"
        );
    }
}
