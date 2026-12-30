//! Primary plugin-to-plugin P2P transport powered by `iroh` (QUIC + active UDP hole-punching).
//!
//! Architecture:
//! - Direct QUIC P2P (`iroh-direct`) is prioritized over WebRTC ICE (`str0m`) for plugin-to-plugin
//!   viewers because `iroh` actively punches NAT/CGNAT with disco coordination and uses QUIC pacing
//!   (eliminating micro-burst UDP packet loss on heavy keyframes).
//! - Falls back transparently to `iroh-relay` when both peers sit behind hard symmetric CGNAT,
//!   while plain browsers continue using WebRTC / HTTPS Relay seamlessly.
//! - Binary frame format matches `watch_html.rs`'s `handleRelayBinary` byte-for-byte so the viewer's
//!   existing hardware WebCodecs `VideoDecoder` + `AudioDecoder` pipeline plays streams directly
//!   with zero transcoding and zero extra CPU cost:
//!   - Video frame (per-frame QUIC uni stream): `[is_key: u8, pts_us: u64le, h264_annex_b...]`
//!   - Opus audio (QUIC unreliable datagram):   `[0x03, sample_rate: u32le, ch: u16le, pts_us: u64le, opus...]`

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointAddr};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::audio_opus::OpusBroadcaster;
use crate::media_rtc::MediaRtcHub;
use crate::platform::AudioManager;
use crate::signaling::SignalingHub;
use crate::utils::{constant_time_eq, generate_token};

pub const IROH_ALPN: &[u8] = b"screenshare-enhanced/media/1";
const MAX_HANDSHAKE_BYTES: usize = 4096;
const MAX_VIDEO_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTROL_BYTES: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IrohHandshakeReq {
    room_id: String,
    token: String,
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IrohHandshakeResp {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codec: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IrohViewerSnapshot {
    pub id: String,
    pub name: String,
    pub mode: String, // "iroh-direct" | "iroh-relay"
    pub rtt_ms: Option<f64>,
    pub sent_frames: u64,
    pub sent_bytes: u64,
    pub dropped_frames: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IrohHostSummary {
    pub enabled: bool,
    pub endpoint_id: Option<String>,
    pub direct_count: usize,
    pub relay_count: usize,
    pub viewers: Vec<IrohViewerSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IrohInfoResponse {
    pub enabled: bool,
    pub alpn: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_addr: Option<EndpointAddr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct ActiveIrohViewer {
    name: String,
    mode: RwLock<String>,
    rtt_ms: RwLock<Option<f64>>,
    sent_frames: AtomicU64,
    sent_bytes: AtomicU64,
    dropped_frames: AtomicU64,
    cancel: CancellationToken,
}

pub struct IrohWatchSession {
    pub session_id: String,
    pub tx: broadcast::Sender<Vec<u8>>,
    pub status_tx: broadcast::Sender<String>,
    pub mode: Arc<RwLock<String>>,
    pub rtt_ms: Arc<RwLock<Option<f64>>>,
    pub keyframe_tx: mpsc::UnboundedSender<()>,
    pub cancel: CancellationToken,
    pub host_name: String,
    pub source_title: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

pub struct IrohManager {
    endpoint: RwLock<Option<Endpoint>>,
    init_lock: Mutex<()>,
    accept_started: AtomicBool,
    host_viewers: DashMap<String, Arc<ActiveIrohViewer>>,
    watch_sessions: DashMap<String, Arc<IrohWatchSession>>,
    shutdown: CancellationToken,
}

fn inspect_connection_path(conn: &Connection) -> (&'static str, Option<f64>) {
    let mut best_ip_selected: Option<f64> = None;
    let mut best_ip: Option<f64> = None;
    let mut best_relay: Option<f64> = None;
    for path in &conn.paths() {
        let rtt = path.rtt().as_secs_f64() * 1000.0;
        let rtt_opt = if rtt.is_finite() && rtt >= 0.0 {
            Some(rtt)
        } else {
            None
        };
        if path.is_ip() {
            if path.is_selected() {
                best_ip_selected = rtt_opt;
            } else if best_ip.is_none() {
                best_ip = rtt_opt;
            }
        } else if path.is_relay() && best_relay.is_none() {
            best_relay = rtt_opt;
        }
    }
    if let Some(r) = best_ip_selected {
        ("iroh-direct", Some(r))
    } else if let Some(r) = best_ip {
        ("iroh-direct", Some(r))
    } else if let Some(r) = best_relay {
        ("iroh-relay", Some(r))
    } else {
        ("iroh-relay", None)
    }
}

async fn write_len_prefixed_json<T: Serialize>(
    send: &mut iroh::endpoint::SendStream,
    value: &T,
) -> Result<(), String> {
    let data = serde_json::to_vec(value).map_err(|e| format!("json encode: {e}"))?;
    let len = (data.len() as u32).to_le_bytes();
    send.write_all(&len)
        .await
        .map_err(|e| format!("write len: {e}"))?;
    send.write_all(&data)
        .await
        .map_err(|e| format!("write body: {e}"))?;
    Ok(())
}

async fn read_len_prefixed_json<T: for<'de> Deserialize<'de>>(
    recv: &mut iroh::endpoint::RecvStream,
    max_len: usize,
) -> Result<T, String> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| format!("read len: {e}"))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > max_len {
        return Err(format!("invalid handshake len: {len}"));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| format!("read body: {e}"))?;
    serde_json::from_slice(&buf).map_err(|e| format!("json decode: {e}"))
}

impl IrohManager {
    pub fn new(shutdown: CancellationToken) -> Self {
        Self {
            endpoint: RwLock::new(None),
            init_lock: Mutex::new(()),
            accept_started: AtomicBool::new(false),
            host_viewers: DashMap::new(),
            watch_sessions: DashMap::new(),
            shutdown,
        }
    }

    /// Lazily binds the `iroh` QUIC endpoint with the N0 preset (Ed25519 identity, DNS/Pkarr lookup,
    /// disco hole-punching, and relay fallback). Zero startup cost until a share or watch begins.
    pub async fn ensure_endpoint(&self) -> Result<Endpoint, String> {
        if let Some(ep) = self.endpoint.read().await.clone() {
            return Ok(ep);
        }
        let _guard = self.init_lock.lock().await;
        if let Some(ep) = self.endpoint.read().await.clone() {
            return Ok(ep);
        }
        let ep = Endpoint::builder(presets::N0)
            .alpns(vec![IROH_ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| format!("iroh bind failed: {e}"))?;
        let id = ep.id();
        *self.endpoint.write().await = Some(ep.clone());
        info!("[iroh] Endpoint bound id={id} alpn={}", String::from_utf8_lossy(IROH_ALPN));
        // Best-effort quick wait for relay/address discovery without stalling forever.
        let _ = tokio::time::timeout(Duration::from_secs(4), ep.online()).await;
        Ok(ep)
    }

    /// Ensures the host accept loop is running so incoming plugin-to-plugin `iroh` viewers connect immediately.
    pub fn ensure_host_listener(
        self: &Arc<Self>,
        hub: Arc<SignalingHub>,
        media_rtc: Arc<MediaRtcHub>,
        opus: Arc<OpusBroadcaster>,
        audio: Arc<AudioManager>,
    ) {
        if self
            .accept_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            let ep = match mgr.ensure_endpoint().await {
                Ok(e) => e,
                Err(e) => {
                    warn!("[iroh] Failed starting host listener: {e}");
                    mgr.accept_started.store(false, Ordering::SeqCst);
                    return;
                }
            };
            info!("[iroh] Host media listener ready (id={})", ep.id());
            loop {
                tokio::select! {
                    _ = mgr.shutdown.cancelled() => break,
                    incoming = ep.accept() => {
                        let Some(inc) = incoming else { break };
                        let mgr_c = mgr.clone();
                        let hub_c = hub.clone();
                        let rtc_c = media_rtc.clone();
                        let opus_c = opus.clone();
                        let audio_c = audio.clone();
                        tokio::spawn(async move {
                            if let Err(e) = mgr_c
                                .handle_incoming_viewer(inc, hub_c, rtc_c, opus_c, audio_c)
                                .await
                            {
                                info!("[iroh] Viewer session ended: {e}");
                            }
                        });
                    }
                }
            }
            mgr.accept_started.store(false, Ordering::SeqCst);
        });
    }

    /// Returns serializable `EndpointAddr` for `/api/iroh-info` (returns instantly once warm).
    pub async fn endpoint_addr(&self) -> Result<EndpointAddr, String> {
        let ep = self.ensure_endpoint().await?;
        Ok(ep.addr())
    }

    pub async fn host_summary(&self) -> IrohHostSummary {
        let ep = self.endpoint.read().await.clone();
        let mut direct_count = 0usize;
        let mut relay_count = 0usize;
        let mut viewers = Vec::new();
        for entry in self.host_viewers.iter() {
            let v = entry.value();
            let mode = v.mode.read().await.clone();
            let rtt_ms = *v.rtt_ms.read().await;
            if mode == "iroh-direct" {
                direct_count += 1;
            } else {
                relay_count += 1;
            }
            viewers.push(IrohViewerSnapshot {
                id: entry.key().clone(),
                name: v.name.clone(),
                mode,
                rtt_ms: rtt_ms.map(|r| (r * 10.0).round() / 10.0),
                sent_frames: v.sent_frames.load(Ordering::Relaxed),
                sent_bytes: v.sent_bytes.load(Ordering::Relaxed),
                dropped_frames: v.dropped_frames.load(Ordering::Relaxed),
            });
        }
        IrohHostSummary {
            enabled: ep.is_some(),
            endpoint_id: ep.map(|e| e.id().to_string()),
            direct_count,
            relay_count,
            viewers,
        }
    }

    pub fn disconnect_all_host_viewers(&self) {
        let keys: Vec<String> = self.host_viewers.iter().map(|e| e.key().clone()).collect();
        for k in keys {
            if let Some((_, v)) = self.host_viewers.remove(&k) {
                v.cancel.cancel();
            }
        }
    }

    async fn handle_incoming_viewer(
        self: Arc<Self>,
        incoming: iroh::endpoint::Incoming,
        hub: Arc<SignalingHub>,
        media_rtc: Arc<MediaRtcHub>,
        opus: Arc<OpusBroadcaster>,
        audio: Arc<AudioManager>,
    ) -> Result<(), String> {
        let remote_hint = incoming.remote_addr();
        let conn = incoming
            .await
            .map_err(|e| format!("accept handshake failed from {remote_hint:?}: {e}"))?;
        let remote_id = conn.remote_id().to_string();
        let (mut ctrl_send, mut ctrl_recv) = conn
            .accept_bi()
            .await
            .map_err(|e| format!("accept_bi failed: {e}"))?;

        let req: IrohHandshakeReq =
            read_len_prefixed_json(&mut ctrl_recv, MAX_HANDSHAKE_BYTES).await?;
        let Some(room) = hub.rooms.get(&req.room_id).map(|e| e.value().clone()) else {
            let _ = write_len_prefixed_json(
                &mut ctrl_send,
                &IrohHandshakeResp {
                    ok: false,
                    error: Some("room_not_found".to_string()),
                    host_name: None,
                    source_title: None,
                    width: None,
                    height: None,
                    fps: None,
                    codec: None,
                },
            )
            .await;
            conn.close(1u32.into(), b"room_not_found");
            return Err("room_not_found".to_string());
        };
        if !constant_time_eq(&req.token, &room.join_token) {
            let _ = write_len_prefixed_json(
                &mut ctrl_send,
                &IrohHandshakeResp {
                    ok: false,
                    error: Some("invalid_token".to_string()),
                    host_name: None,
                    source_title: None,
                    width: None,
                    height: None,
                    fps: None,
                    codec: None,
                },
            )
            .await;
            conn.close(2u32.into(), b"invalid_token");
            return Err("invalid_token".to_string());
        }

        #[cfg(not(windows))]
        {
            let _ = (media_rtc, opus, audio, remote_id);
            let _ = write_len_prefixed_json(
                &mut ctrl_send,
                &IrohHandshakeResp {
                    ok: false,
                    error: Some("native_stream_unavailable".to_string()),
                    host_name: None,
                    source_title: None,
                    width: None,
                    height: None,
                    fps: None,
                    codec: None,
                },
            )
            .await;
            return Err("native_stream_unavailable".to_string());
        }

        #[cfg(windows)]
        {
            let Some(streamer) = media_rtc.streamer().await else {
                let _ = write_len_prefixed_json(
                    &mut ctrl_send,
                    &IrohHandshakeResp {
                        ok: false,
                        error: Some("no_active_stream".to_string()),
                        host_name: None,
                        source_title: None,
                        width: None,
                        height: None,
                        fps: None,
                        codec: None,
                    },
                )
                .await;
                conn.close(3u32.into(), b"no_active_stream");
                return Err("no_active_stream".to_string());
            };

            let (w, h, fps, _) = streamer.config_snapshot();
            let source_title = room.source_title.read().await.clone();
            write_len_prefixed_json(
                &mut ctrl_send,
                &IrohHandshakeResp {
                    ok: true,
                    error: None,
                    host_name: Some(room.host_name.clone()),
                    source_title: Some(source_title),
                    width: Some(w),
                    height: Some(h),
                    fps: Some(fps),
                    codec: Some("H264".to_string()),
                },
            )
            .await?;

            let viewer_id = format!("iroh-{}-{}", &remote_id[..remote_id.len().min(8)], generate_token(4));
            let viewer_name = if req.name.trim().is_empty() {
                "Espectador".to_string()
            } else {
                req.name.trim().chars().take(48).collect()
            };
            let (init_mode, init_rtt) = inspect_connection_path(&conn);
            let cancel = CancellationToken::new();
            let active = Arc::new(ActiveIrohViewer {
                name: viewer_name.clone(),
                mode: RwLock::new(init_mode.to_string()),
                rtt_ms: RwLock::new(init_rtt),
                sent_frames: AtomicU64::new(0),
                sent_bytes: AtomicU64::new(0),
                dropped_frames: AtomicU64::new(0),
                cancel: cancel.clone(),
            });
            self.host_viewers.insert(viewer_id.clone(), active.clone());
            info!(
                "[iroh] Accepted viewer {viewer_id} ({viewer_name}) mode={init_mode} rtt={:?}ms",
                init_rtt.map(|r| r.round())
            );

            opus.ensure_started(audio);
            let mut vrx = streamer.subscribe();
            let mut orx = opus.subscribe();
            streamer.request_keyframe();

            let (vtx, mut vqueue) = mpsc::channel::<Vec<u8>>(4);
            let active_for_vid = active.clone();
            let streamer_for_vid = streamer.clone();
            let cancel_for_vid = cancel.clone();
            let vid_feed = tokio::spawn(async move {
                let mut waited_kf = false;
                loop {
                    tokio::select! {
                        _ = cancel_for_vid.cancelled() => break,
                        res = vrx.recv() => {
                            let pkt = match res {
                                Ok(p) => p,
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                    waited_kf = false;
                                    streamer_for_vid.request_keyframe();
                                    active_for_vid.dropped_frames.fetch_add(1, Ordering::Relaxed);
                                    continue;
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            };
                            if !waited_kf {
                                if !pkt.is_keyframe {
                                    streamer_for_vid.request_keyframe();
                                    continue;
                                }
                                waited_kf = true;
                            }
                            let mut buf = Vec::with_capacity(9 + pkt.data.len());
                            buf.push(if pkt.is_keyframe { 1u8 } else { 0u8 });
                            buf.extend_from_slice(&pkt.pts_us.to_le_bytes());
                            buf.extend_from_slice(&pkt.data);
                            match vtx.try_send(buf) {
                                Ok(()) => {}
                                Err(mpsc::error::TrySendError::Full(_)) => {
                                    // Drop stale frame cleanly and recover on next IDR
                                    waited_kf = false;
                                    active_for_vid.dropped_frames.fetch_add(1, Ordering::Relaxed);
                                    streamer_for_vid.request_keyframe();
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => break,
                            }
                        }
                    }
                }
            });

            // Control reader (viewer can send "kf" to request an immediate IDR)
            let streamer_ctrl = streamer.clone();
            let cancel_ctrl = cancel.clone();
            let ctrl_task = tokio::spawn(async move {
                let mut buf = [0u8; MAX_CONTROL_BYTES];
                loop {
                    tokio::select! {
                        _ = cancel_ctrl.cancelled() => break,
                        r = ctrl_recv.read(&mut buf) => {
                            match r {
                                Ok(Some(n)) => {
                                    if &buf[..n.min(2)] == b"kf" {
                                        streamer_ctrl.request_keyframe();
                                    }
                                }
                                _ => {
                                    cancel_ctrl.cancel();
                                    break;
                                }
                            }
                        }
                    }
                }
            });

            // Main sender loop: QUIC uni-streams for video (zero HoL blocking) + datagrams for Opus audio
            let mut path_tick = tokio::time::interval(Duration::from_secs(2));
            let mut last_logged_mode = init_mode.to_string();
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = self.shutdown.cancelled() => break,
                    _ = path_tick.tick() => {
                        let (m, rtt) = inspect_connection_path(&conn);
                        *active.mode.write().await = m.to_string();
                        *active.rtt_ms.write().await = rtt;
                        if m != last_logged_mode {
                            info!(
                                "[iroh] Path switched for {viewer_id} ({viewer_name}): {last_logged_mode} -> {m} (rtt={:?}ms)",
                                rtt.map(|x| x.round())
                            );
                            last_logged_mode = m.to_string();
                        }
                    }
                    a_res = orx.recv() => {
                        if let Ok(opkt) = a_res {
                            let mut abuf = Vec::with_capacity(15 + opkt.data.len());
                            abuf.push(0x03u8);
                            abuf.extend_from_slice(&opkt.sample_rate.to_le_bytes());
                            abuf.extend_from_slice(&opkt.channels.to_le_bytes());
                            abuf.extend_from_slice(&opkt.pts_us.to_le_bytes());
                            abuf.extend_from_slice(&opkt.data);
                            let _ = conn.send_datagram(abuf.into());
                        }
                    }
                    Some(frame_buf) = vqueue.recv() => {
                        let flen = frame_buf.len() as u64;
                        let Ok(mut uni) = conn.open_uni().await else {
                            break;
                        };
                        if uni.write_all(&frame_buf).await.is_err() || uni.finish().is_err() {
                            break;
                        }
                        active.sent_frames.fetch_add(1, Ordering::Relaxed);
                        active.sent_bytes.fetch_add(flen, Ordering::Relaxed);
                    }
                }
            }

            cancel.cancel();
            vid_feed.abort();
            ctrl_task.abort();
            self.host_viewers.remove(&viewer_id);
            conn.close(0u32.into(), b"bye");
            info!("[iroh] Disconnected viewer {viewer_id} ({viewer_name})");
            Ok(())
        }
    }

    /// Viewer side: connects directly to a host's `iroh` endpoint from its `watchUrl`,
    /// verifies room token over QUIC, and returns a local session fed into `/api/iroh/watch/ws`.
    pub async fn start_watch_session(
        self: &Arc<Self>,
        watch_url: &str,
        viewer_name: &str,
    ) -> Result<Arc<IrohWatchSession>, String> {
        let parsed = reqwest::Url::parse(watch_url).map_err(|e| format!("URL inválida: {e}"))?;
        let room_id = parsed
            .query_pairs()
            .find(|(k, _)| k == "room")
            .map(|(_, v)| v.to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "falta room en watchUrl".to_string())?;
        let join_token = parsed
            .query_pairs()
            .find(|(k, _)| k == "token")
            .map(|(_, v)| v.to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "falta token en watchUrl".to_string())?;
        let origin = parsed.origin().ascii_serialization();
        let info_url = format!(
            "{origin}/api/iroh-info?room={room_id}&token={join_token}"
        );

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .map_err(|e| format!("http client: {e}"))?;
        let resp = client
            .get(&info_url)
            .send()
            .await
            .map_err(|e| format!("iroh-info fetch failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("host no soporta iroh (HTTP {})", resp.status()));
        }
        let body = resp
            .text()
            .await
            .map_err(|e| format!("iroh-info read failed: {e}"))?;
        let info: IrohInfoResponse = serde_json::from_str(&body)
            .map_err(|e| format!("iroh-info json inválido: {e}"))?;
        let Some(addr) = info.endpoint_addr else {
            return Err(info.error.unwrap_or_else(|| "host sin dirección iroh".to_string()));
        };

        let host_ep = self.ensure_endpoint().await?;
        let is_self_target = addr.id == host_ep.id();
        let temp_ep = if is_self_target {
            // Host watching its own stream on the same daemon: bind a dedicated ephemeral client endpoint
            // so QUIC mutual TLS runs cleanly across two distinct Ed25519 identities.
            let c = Endpoint::builder(presets::N0)
                .alpns(vec![IROH_ALPN.to_vec()])
                .bind()
                .await
                .map_err(|e| format!("iroh client bind failed: {e}"))?;
            let _ = tokio::time::timeout(Duration::from_secs(3), c.online()).await;
            Some(c)
        } else {
            None
        };
        let ep = temp_ep.as_ref().unwrap_or(&host_ep);
        let started = Instant::now();
        let conn = tokio::time::timeout(Duration::from_secs(10), ep.connect(addr, IROH_ALPN))
            .await
            .map_err(|_| "tiempo agotado conectando por iroh".to_string())?
            .map_err(|e| format!("iroh connect failed: {e}"))?;

        let (mut ctrl_send, mut ctrl_recv) = conn
            .open_bi()
            .await
            .map_err(|e| format!("iroh open_bi failed: {e}"))?;
        write_len_prefixed_json(
            &mut ctrl_send,
            &IrohHandshakeReq {
                room_id,
                token: join_token,
                name: viewer_name.to_string(),
            },
        )
        .await?;
        let hs: IrohHandshakeResp =
            tokio::time::timeout(Duration::from_secs(6), read_len_prefixed_json(&mut ctrl_recv, MAX_HANDSHAKE_BYTES))
                .await
                .map_err(|_| "timeout en handshake iroh".to_string())??;
        if !hs.ok {
            conn.close(4u32.into(), b"rejected");
            return Err(hs.error.unwrap_or_else(|| "rechazado por el host".to_string()));
        }

        let (init_mode, init_rtt) = inspect_connection_path(&conn);
        info!(
            "[iroh] Connected to host in {}ms | mode={init_mode} rtt={:?}ms res={}x{}@{}",
            started.elapsed().as_millis(),
            init_rtt.map(|r| r.round()),
            hs.width.unwrap_or(0),
            hs.height.unwrap_or(0),
            hs.fps.unwrap_or(0)
        );

        let session_id = generate_token(12);
        let (tx, _) = broadcast::channel::<Vec<u8>>(32);
        let (status_tx, _) = broadcast::channel::<String>(16);
        let (keyframe_tx, mut keyframe_rx) = mpsc::unbounded_channel::<()>();
        let cancel = CancellationToken::new();
        let mode = Arc::new(RwLock::new(init_mode.to_string()));
        let rtt_ms = Arc::new(RwLock::new(init_rtt));

        let session = Arc::new(IrohWatchSession {
            session_id: session_id.clone(),
            tx: tx.clone(),
            status_tx: status_tx.clone(),
            mode: mode.clone(),
            rtt_ms: rtt_ms.clone(),
            keyframe_tx,
            cancel: cancel.clone(),
            host_name: hs.host_name.unwrap_or_else(|| "Host".to_string()),
            source_title: hs.source_title.unwrap_or_else(|| "Pantalla".to_string()),
            width: hs.width.unwrap_or(1920),
            height: hs.height.unwrap_or(1080),
            fps: hs.fps.unwrap_or(60),
        });
        self.watch_sessions.insert(session_id.clone(), session.clone());

        let mgr = self.clone();
        let sid = session_id.clone();
        tokio::spawn(async move {
            let mut path_tick = tokio::time::interval(Duration::from_secs(2));
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = mgr.shutdown.cancelled() => break,
                    Some(()) = keyframe_rx.recv() => {
                        let _ = ctrl_send.write_all(b"kf").await;
                    }
                    _ = path_tick.tick() => {
                        let (m, rtt) = inspect_connection_path(&conn);
                        *mode.write().await = m.to_string();
                        *rtt_ms.write().await = rtt;
                        let _ = status_tx.send(
                            serde_json::json!({
                                "type": "iroh-path",
                                "mode": m,
                                "rttMs": rtt.map(|r| (r * 10.0).round() / 10.0)
                            })
                            .to_string(),
                        );
                    }
                    dg = conn.read_datagram() => {
                        match dg {
                            Ok(bytes) => {
                                let _ = tx.send(bytes.to_vec());
                            }
                            Err(_) => break,
                        }
                    }
                    uni_res = conn.accept_uni() => {
                        match uni_res {
                            Ok(mut recv) => {
                                let tx_c = tx.clone();
                                tokio::spawn(async move {
                                    if let Ok(bytes) = recv.read_to_end(MAX_VIDEO_FRAME_BYTES).await {
                                        if bytes.len() >= 10 {
                                            let _ = tx_c.send(bytes);
                                        }
                                    }
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            let _ = status_tx.send(serde_json::json!({ "type": "iroh-closed" }).to_string());
            conn.close(0u32.into(), b"viewer_done");
            if let Some(ep_tmp) = temp_ep {
                ep_tmp.close().await;
            }
            mgr.watch_sessions.remove(&sid);
        });

        Ok(session)
    }

    pub fn get_watch_session(&self, session_id: &str) -> Option<Arc<IrohWatchSession>> {
        self.watch_sessions.get(session_id).map(|e| e.value().clone())
    }

    pub fn stop_watch_session(&self, session_id: &str) {
        if let Some((_, sess)) = self.watch_sessions.remove(session_id) {
            sess.cancel.cancel();
        }
    }

    pub async fn shutdown(&self) {
        self.disconnect_all_host_viewers();
        let ws_ids: Vec<String> = self.watch_sessions.iter().map(|e| e.key().clone()).collect();
        for id in ws_ids {
            self.stop_watch_session(&id);
        }
        if let Some(ep) = self.endpoint.write().await.take() {
            ep.close().await;
        }
    }
}
