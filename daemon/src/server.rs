use crate::audio_opus::{f32_le_bytes_to_i16_le_bytes, OpusBroadcaster};
use crate::media_rtc::MediaRtcHub;
use crate::platform::{self, AudioManager};
use crate::signaling::{PeerConn, SignalingHub};
use crate::tunnel::TunnelManager;
use crate::turn_client::TurnConfig;
use crate::types::{AudioStartRequest, RoomCreateRequest};
use crate::utils::{constant_time_eq, detect_lan_ip, generate_token};
use crate::watch_html::WATCH_HTML;
use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Query, State,
    },
    http::{header, HeaderMap, Method, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::mpsc;
use tower_http::cors::{Any, CorsLayer};

#[derive(Clone)]
pub struct AppState {
    pub media_port: u16,
    pub auth_token: String,
    pub hub: Arc<SignalingHub>,
    pub audio: Arc<AudioManager>,
    pub opus: Arc<OpusBroadcaster>,
    pub tunnel: Arc<TunnelManager>,
    pub media_rtc: Arc<MediaRtcHub>,
}

fn extract_client_ip(headers: &HeaderMap, peer_addr: SocketAddr) -> String {
    // Only trust proxy forwarding headers when the TCP peer is loopback (e.g. cloudflared / local nginx).
    if peer_addr.ip().is_loopback() {
        if let Some(cf) = headers.get("cf-connecting-ip").and_then(|v| v.to_str().ok()) {
            let trimmed = cf.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(first) = xff.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
                return first.to_string();
            }
        }
    }
    peer_addr.ip().to_string()
}

fn check_auth(state: &AppState, headers: &HeaderMap, query_token: Option<&str>) -> bool {
    if let Some(hdr) = headers.get("x-screenshare-token").and_then(|v| v.to_str().ok()) {
        if constant_time_eq(hdr, &state.auth_token) {
            return true;
        }
    }
    if let Some(q) = query_token {
        if constant_time_eq(q, &state.auth_token) {
            return true;
        }
    }
    false
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "unauthorized" }))).into_response()
}

pub fn build_public_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE]);
    Router::new()
        .route("/health", get(|| async { Json(serde_json::json!({ "ok": true, "service": "screenshare-enhanced" })) }))
        .route("/api/room-alive", get(api_room_alive))
        .route("/", get(watch_page_handler))
        .route("/watch", get(watch_page_handler))
        .route("/preview.jpg", get(preview_image_handler))
        .route("/ws", get(ws_signaling_handler))
        .layer(cors)
        .with_state(state)
}

pub fn build_control_router(state: AppState) -> Router {
    Router::new()
        .route("/api/capabilities", get(api_capabilities))
        .route("/api/sources", get(api_sources))
        .route("/api/audio/start", post(api_audio_start))
        .route("/api/audio/stop", post(api_audio_stop))
        .route("/api/audio/status", get(api_audio_status))
        .route("/api/audio/ws", get(api_audio_ws))
        .route("/api/room/create", post(api_room_create))
        .route("/api/room/preview", post(api_room_preview))
        .route("/api/room/close", post(api_room_close))
        .route("/api/room/status", get(api_room_status))
        .route("/api/stream/start", post(api_stream_start))
        .route("/api/stream/stop", post(api_stream_stop))
        .route("/api/stream/stats", get(api_stream_stats))
        .route("/api/stream/config", post(api_stream_config))
        .route("/api/stream/preview-ws", get(api_stream_preview_ws))
        .route("/api/tunnel/start", post(api_tunnel_start))
        .route("/api/tunnel/stop", post(api_tunnel_stop))
        .route("/api/tunnel/status", get(api_tunnel_status))
        .with_state(state)
}

#[derive(Deserialize)]
struct WatchQuery {
    room: Option<String>,
    token: Option<String>,
}

fn escape_html_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn api_room_alive(
    State(state): State<AppState>,
    Query(q): Query<WatchQuery>,
) -> Response {
    let (Some(room_id), Some(token)) = (q.room.as_deref(), q.token.as_deref()) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "alive": false }))).into_response();
    };
    let alive = state.hub.validate_join(room_id, token, "viewer").is_some();
    let status = if alive { StatusCode::OK } else { StatusCode::NOT_FOUND };
    (status, Json(serde_json::json!({ "alive": alive }))).into_response()
}

async fn watch_page_handler(
    State(state): State<AppState>,
    Query(q): Query<WatchQuery>,
    headers: HeaderMap,
) -> Html<String> {
    let mut title = "ScreenShare Enhanced — P2P Directo".to_string();
    let mut desc = "Transmisión P2P directa de alta calidad sin APIs de Discord.".to_string();
    let mut og_image = String::new();

    let mut og_url = String::new();
    if let (Some(room_id), Some(token)) = (q.room.as_deref(), q.token.as_deref()) {
        if let Some(room) = state.hub.validate_join(room_id, token, "viewer") {
            let src = room.source_title.read().await.clone();
            let prof = room.profile.read().await.clone();
            title = format!("Ver {} — {}", src, room.host_name);
            desc = format!("En directo por {} • Perfil {} • P2P Directo", room.host_name, prof);
            if let Some(pub_url) = state.tunnel.state().public_url {
                let base = pub_url.trim_end_matches('/');
                og_image = format!("{}/preview.jpg?room={}&token={}", base, room_id, room.preview_token);
                og_url = format!("{}/watch?room={}&token={}", base, room_id, token);
            } else if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
                let proto = if host.contains("trycloudflare.com") { "https" } else { "http" };
                og_image = format!("{}://{}/preview.jpg?room={}&token={}", proto, host, room_id, room.preview_token);
                og_url = format!("{}://{}/watch?room={}&token={}", proto, host, room_id, token);
            }
        }
    }

    let mut og_tags = format!(
        r##"<meta property="og:type" content="website" />
<meta property="og:site_name" content="ScreenShare Enhanced" />
<meta property="og:title" content="{}" />
<meta property="og:description" content="{}" />
<meta name="theme-color" content="#f5c542" />"##,
        escape_html_attr(&title),
        escape_html_attr(&desc)
    );
    if !og_url.is_empty() {
        og_tags.push_str(&format!(
            "\n<meta property=\"og:url\" content=\"{}\" />",
            escape_html_attr(&og_url)
        ));
    }
    if !og_image.is_empty() {
        og_tags.push_str(&format!(
            r#"
<meta property="og:image" content="{}" />
<meta property="og:image:type" content="image/jpeg" />
<meta property="og:image:width" content="640" />
<meta property="og:image:height" content="360" />
<meta name="twitter:card" content="summary_large_image" />
<meta name="twitter:image" content="{}" />"#,
            escape_html_attr(&og_image),
            escape_html_attr(&og_image)
        ));
    }

    let html = WATCH_HTML.replace(
        "<title>ScreenShare Enhanced — P2P Directo</title>",
        &format!("<title>{}</title>\n{}", escape_html_attr(&title), og_tags),
    );
    Html(html)
}

async fn preview_image_handler(
    State(state): State<AppState>,
    Query(q): Query<WatchQuery>,
) -> Response {
    let (Some(room_id), Some(token)) = (q.room.as_deref(), q.token.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(room) = state.hub.validate_preview(room_id, token) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let guard = room.preview_jpeg.read().await;
    if let Some(ref bytes) = *guard {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "no-store, private"),
            ],
            bytes.clone(),
        )
            .into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn api_room_preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    if body.is_empty() || body.len() > 2 * 1024 * 1024 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "invalid preview size" }))).into_response();
    }
    if let Some(entry) = state.hub.rooms.iter().next() {
        *entry.value().preview_jpeg.write().await = Some(body.to_vec());
        return Json(serde_json::json!({ "ok": true, "bytes": body.len() })).into_response();
    }
    (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "no active room" }))).into_response()
}

#[derive(Deserialize)]
struct WsJoinQuery {
    room: String,
    token: String,
    role: Option<String>,
    name: Option<String>,
}

async fn ws_signaling_handler(
    State(state): State<AppState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<WsJoinQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let role = if q.role.as_deref() == Some("host") { "host" } else { "viewer" };
    let Some(room) = state.hub.validate_join(&q.room, &q.token, role) else {
        return (StatusCode::FORBIDDEN, "invalid room or token").into_response();
    };
    if role == "viewer" {
        let client_ip = extract_client_ip(&headers, peer_addr);
        if let Err(reason) = room.check_join_rate_limit_for_ip(&client_ip) {
            let status = if reason == "room_full" {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            return (status, reason).into_response();
        }
    }
    let name = q
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| if role == "host" { "Host".to_string() } else { "Espectador".to_string() });
    let role_str = role.to_string();

    ws.max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| handle_signaling_socket(state, room, socket, role_str, name))
}

async fn handle_signaling_socket(
    state: AppState,
    room: Arc<crate::signaling::SignalingRoom>,
    socket: WebSocket,
    role: String,
    name: String,
) {
    let peer_id = generate_token(6);
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    let meta = crate::signaling::PeerMeta {
        peer_id: peer_id.clone(),
        name: name.clone(),
        role: role.clone(),
        codecs: Vec::new(),
    };
    room.peers.insert(peer_id.clone(), PeerConn { meta: meta.clone(), tx });

    // Assign P2P swarm slot before sending welcome so the viewer knows whether it connects to host or a parent peer.
    let native_active = role == "viewer" && state.media_rtc.is_active().await;
    let (swarm_direct, parent_peer_id, swarm_depth) = if native_active {
        room.assign_swarm_slot(&peer_id)
    } else {
        (true, None, 0)
    };

    let profile = room.profile.read().await.clone();
    let source_title = room.source_title.read().await.clone();
    let (ice_servers, ice_policy) = room.public_ice_config_json();
    let welcome = serde_json::json!({
        "type": "welcome",
        "peerId": peer_id,
        "role": role,
        "roomId": room.room_id,
        "hostName": room.host_name,
        "profile": profile,
        "sourceTitle": source_title,
        "parentPeerId": parent_peer_id,
        "swarmDirect": swarm_direct,
        "swarmDepth": swarm_depth,
        "iceServers": ice_servers,
        "iceTransportPolicy": ice_policy,
        "peers": room.peer_list()
    })
    .to_string();
    let _ = ws_tx.send(Message::Text(welcome.into())).await;

    room.broadcast(
        &serde_json::json!({
            "type": "peer-joined",
            "peer": meta
        })
        .to_string(),
        Some(&peer_id),
    );

    // Phase 3: If native GPU NVENC stream is active, either serve directly via str0m
    // or attach peer-to-peer to a healthy parent viewer (unlimited swarm tree!).
    let mut is_native_viewer = false;
    if native_active {
        if swarm_direct {
            is_native_viewer = state.media_rtc.spawn_viewer_peer(peer_id.clone(), room.clone()).await;
        } else if let Some(ref pid) = parent_peer_id {
            state.media_rtc.mark_peer_swarm(&peer_id, name.clone());
            room.send_to(
                pid,
                serde_json::json!({
                    "type": "swarm-add-child",
                    "childId": peer_id,
                    "childName": name
                })
                .to_string(),
            );
            tracing::info!("[swarm] Viewer {peer_id} ({name}) attached to parent viewer {pid} (depth={swarm_depth})");
        }
    }

    // Dedicated bounded channel for automatic HTTPS/WSS H.264 relay fallback (works behind ANY CGNAT/VPN/firewall!)
    let (relay_tx, mut relay_rx) = mpsc::channel::<Vec<u8>>(32);
    let mut relay_task: Option<tokio::task::JoinHandle<()>> = None;

    let send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(msg) = rx.recv() => {
                    if ws_tx.send(Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                }
                Some(bin) = relay_rx.recv() => {
                    if ws_tx.send(Message::Binary(bin.into())).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    });

    while let Some(Ok(frame)) = ws_rx.next().await {
        match frame {
            Message::Text(txt) => {
                if role == "viewer" {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                        match val.get("type").and_then(|v| v.as_str()) {
                            Some("stream-ready") => {
                                let attached_queued = room.mark_stream_ready(&peer_id);
                                for (qid, pid, depth) in attached_queued {
                                    let qname = room
                                        .peers
                                        .get(&qid)
                                        .map(|p| p.meta.name.clone())
                                        .unwrap_or_else(|| "Espectador".to_string());
                                    state.media_rtc.mark_peer_swarm(&qid, qname.clone());
                                    room.send_to(
                                        &qid,
                                        serde_json::json!({
                                            "type": "swarm-attached",
                                            "parentPeerId": pid,
                                            "swarmDepth": depth
                                        })
                                        .to_string(),
                                    );
                                    room.send_to(
                                        &pid,
                                        serde_json::json!({
                                            "type": "swarm-add-child",
                                            "childId": qid,
                                            "childName": qname
                                        })
                                        .to_string(),
                                    );
                                    tracing::info!("[swarm] Queued viewer {qid} attached to ready parent {pid} (depth={depth})");
                                }
                                continue;
                            }
                            Some("swarm-stats") => {
                                let rtt = val.get("rttMs").and_then(|v| v.as_f64());
                                let loss = val.get("lossPct").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                                let can_relay = val.get("canRelay").and_then(|v| v.as_bool()).unwrap_or(false);
                                room.update_peer_health(&peer_id, rtt, loss, can_relay);
                                continue;
                            }
                            Some("viewer-diag") => {
                                let vname = room.peers.get(&peer_id).map(|p| p.meta.name.clone()).unwrap_or_else(|| "Espectador".to_string());
                                let diag_json = val.get("diag").map(|d| d.to_string()).unwrap_or_else(|| txt.to_string());
                                tracing::info!("[viewer-diag] {peer_id} ({vname}): {diag_json}");
                                continue;
                            }
                            Some("swarm-reattach") => {
                                if state.media_rtc.is_active().await {
                                    let (direct, new_parent, depth) = room.assign_swarm_slot(&peer_id);
                                    if direct {
                                        is_native_viewer = state.media_rtc.spawn_viewer_peer(peer_id.clone(), room.clone()).await;
                                        room.send_to(
                                            &peer_id,
                                            serde_json::json!({
                                                "type": "swarm-attached",
                                                "parentPeerId": serde_json::Value::Null,
                                                "swarmDepth": 0
                                            })
                                            .to_string(),
                                        );
                                    } else if let Some(ref pid) = new_parent {
                                        is_native_viewer = false;
                                        state.media_rtc.mark_peer_swarm(&peer_id, name.clone());
                                        room.send_to(
                                            &peer_id,
                                            serde_json::json!({
                                                "type": "swarm-attached",
                                                "parentPeerId": pid,
                                                "swarmDepth": depth
                                            })
                                            .to_string(),
                                        );
                                        room.send_to(
                                            pid,
                                            serde_json::json!({
                                                "type": "swarm-add-child",
                                                "childId": peer_id,
                                                "childName": name
                                            })
                                            .to_string(),
                                        );
                                    }
                                }
                                continue;
                            }
                            Some("relay-start") => {
                                if relay_task.is_none() {
                                    let reason = val.get("reason").and_then(|v| v.as_str()).unwrap_or("auto");
                                    let want_pcm16 = val.get("audioCodec").and_then(|v| v.as_str()) == Some("pcm16");
                                    if !room.try_acquire_relay_slot(&peer_id) {
                                        tracing::warn!("[relay] Viewer {peer_id} denied: relay_full (max={})", room.max_relay_viewers);
                                        room.send_to(
                                            &peer_id,
                                            serde_json::json!({
                                                "type": "relay-denied",
                                                "reason": "relay_full",
                                                "maxRelay": room.max_relay_viewers
                                            }).to_string(),
                                        );
                                        continue;
                                    }
                                    #[cfg(windows)]
                                    if let Some(streamer) = state.media_rtc.streamer().await {
                                        // Stop unused UDP peer & free direct host slot while keeping viewer counted!
                                        room.mark_peer_relay_mode(&peer_id);
                                        let vname = room.peers.get(&peer_id).map(|p| p.meta.name.clone()).unwrap_or_else(|| "Espectador".to_string());
                                        state.media_rtc.mark_peer_relay(&peer_id, vname.clone());
                                        state.opus.ensure_started(state.audio.clone());
                                        let mut vrx = streamer.subscribe();
                                        let mut orx = state.opus.subscribe();
                                        let mut arx = state.audio.subscribe();
                                        let rtx = relay_tx.clone();
                                        let rtx_audio = relay_tx.clone();
                                        let pid = peer_id.clone();
                                        let room_clone = room.clone();
                                        streamer.request_keyframe();
                                        let init_stats = streamer.stats();
                                        let audio_label = if want_pcm16 { "pcm-i16-48k" } else { "opus-48k-128k" };
                                        tracing::info!(
                                            "[relay] Viewer {pid} ({vname}) switched to HTTPS/WSS H.264+{audio_label} relay (reason={reason}) | host_adapter='{}' encoder='{}' hw={} running={} target_fps={} enc_fps={} pkts={} kf={} last_err={:?}",
                                            init_stats.adapter,
                                            init_stats.encoder,
                                            init_stats.hardware,
                                            init_stats.running,
                                            init_stats.target_fps,
                                            init_stats.encoded_fps,
                                            init_stats.packets_sent,
                                            init_stats.keyframes,
                                            init_stats.last_error
                                        );
                                        room_clone.send_to(
                                            &pid,
                                            serde_json::json!({ "type": "relay-ready", "codec": "H264", "audio": audio_label, "host": init_stats }).to_string(),
                                        );
                                        relay_task = Some(tokio::spawn(async move {
                                            let mut waited_kf = false;
                                            let mut sent_pkts = 0u64;
                                            let mut sent_kf = 0u64;
                                            let mut sent_bytes = 0u64;
                                            let mut sent_audio = 0u64;
                                            let mut dropped = 0u64;
                                            let mut lagged = 0u64;
                                            let started = std::time::Instant::now();
                                            let mut last_diag = std::time::Instant::now();
                                            let mut warned_no_kf = false;
                                            loop {
                                                tokio::select! {
                                                    o_res = orx.recv(), if !want_pcm16 => {
                                                        if let Ok(opkt) = o_res {
                                                            // Tag 0x03 + sampleRate u32 LE + channels u16 LE + pts_us u64 LE + Opus frame (~320 B / 20 ms = 128 kbps!)
                                                            let mut abuf = Vec::with_capacity(15 + opkt.data.len());
                                                            abuf.push(0x03u8);
                                                            abuf.extend_from_slice(&opkt.sample_rate.to_le_bytes());
                                                            abuf.extend_from_slice(&opkt.channels.to_le_bytes());
                                                            abuf.extend_from_slice(&opkt.pts_us.to_le_bytes());
                                                            abuf.extend_from_slice(&opkt.data);
                                                            if rtx_audio.try_send(abuf).is_ok() {
                                                                sent_audio += 1;
                                                            }
                                                        }
                                                    }
                                                    a_res = arx.recv(), if want_pcm16 => {
                                                        if let Ok(chunk) = a_res {
                                                            // Legacy fallback tag 0x04 + sampleRate u32 LE + channels u16 LE + clamped Int16 LE PCM
                                                            let i16_bytes = f32_le_bytes_to_i16_le_bytes(&chunk.pcm_f32_le);
                                                            let mut abuf = Vec::with_capacity(7 + i16_bytes.len());
                                                            abuf.push(0x04u8);
                                                            abuf.extend_from_slice(&48_000u32.to_le_bytes());
                                                            abuf.extend_from_slice(&2u16.to_le_bytes());
                                                            abuf.extend_from_slice(&i16_bytes);
                                                            if rtx_audio.try_send(abuf).is_ok() {
                                                                sent_audio += 1;
                                                            }
                                                        }
                                                    }
                                                    v_res = tokio::time::timeout(
                                                        std::time::Duration::from_secs(2),
                                                        vrx.recv(),
                                                    ) => {
                                                        match v_res {
                                                            Ok(Ok(pkt)) => {
                                                                if !waited_kf {
                                                                    if !pkt.is_keyframe {
                                                                        streamer.request_keyframe();
                                                                        continue;
                                                                    }
                                                                    waited_kf = true;
                                                                    tracing::info!(
                                                                        "[relay] Viewer {pid}: first IDR keyframe sent ({} B, pts={})",
                                                                        pkt.data.len(),
                                                                        pkt.pts_us
                                                                    );
                                                                }
                                                                let pkt_len = pkt.data.len() as u64;
                                                                let is_kf = pkt.is_keyframe;
                                                                let mut frame_buf = Vec::with_capacity(9 + pkt.data.len());
                                                                frame_buf.push(if is_kf { 1u8 } else { 0u8 });
                                                                frame_buf.extend_from_slice(&pkt.pts_us.to_le_bytes());
                                                                frame_buf.extend_from_slice(&pkt.data);
                                                                match rtx.try_send(frame_buf) {
                                                                    Ok(()) => {
                                                                        sent_pkts += 1;
                                                                        sent_bytes += pkt_len;
                                                                        if is_kf { sent_kf += 1; }
                                                                    }
                                                                    Err(mpsc::error::TrySendError::Full(_)) => {
                                                                        dropped += 1;
                                                                        waited_kf = false;
                                                                        streamer.request_keyframe();
                                                                    }
                                                                    Err(mpsc::error::TrySendError::Closed(_)) => break,
                                                                }
                                                            }
                                                            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(n))) => {
                                                                lagged += n;
                                                                waited_kf = false;
                                                                streamer.request_keyframe();
                                                            }
                                                            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                                                                tracing::warn!("[relay] Viewer {pid}: streamer broadcast channel closed");
                                                                break;
                                                            }
                                                            Err(_) => {
                                                                streamer.request_keyframe();
                                                            }
                                                        }
                                                    }
                                                }
                                                if last_diag.elapsed().as_secs() >= 2 {
                                                    let hs = streamer.stats();
                                                    if sent_pkts == 0 && !warned_no_kf && started.elapsed().as_secs() >= 2 {
                                                        warned_no_kf = true;
                                                        tracing::warn!(
                                                            "[relay] Viewer {pid}: 0 packets sent after {}s! host_running={} enc='{}' hw={} host_pkts={} host_kf={} host_fps={} last_err={:?}",
                                                            started.elapsed().as_secs(),
                                                            hs.running, hs.encoder, hs.hardware, hs.packets_sent, hs.keyframes, hs.encoded_fps, hs.last_error
                                                        );
                                                    }
                                                    room_clone.send_to(
                                                        &pid,
                                                        serde_json::json!({
                                                            "type": "relay-diag",
                                                            "host": hs,
                                                            "relay": {
                                                                "sentPkts": sent_pkts,
                                                                "sentKf": sent_kf,
                                                                "sentBytes": sent_bytes,
                                                                "sentAudio": sent_audio,
                                                                "dropped": dropped,
                                                                "lagged": lagged,
                                                                "waitingKf": !waited_kf,
                                                                "uptimeSec": started.elapsed().as_secs()
                                                            }
                                                        }).to_string(),
                                                    );
                                                    last_diag = std::time::Instant::now();
                                                }
                                            }
                                            tracing::info!(
                                                "[relay] Viewer {pid} relay loop ended (sent_pkts={sent_pkts} sent_kf={sent_kf} sent_audio={sent_audio} dropped={dropped} lagged={lagged})"
                                            );
                                        }));
                                        continue;
                                    } else {
                                        room.release_relay_slot();
                                        tracing::warn!("[relay] Viewer {peer_id} requested relay-start (reason={reason}), but native GPU streamer is NOT active!");
                                        room.send_to(
                                            &peer_id,
                                            serde_json::json!({
                                                "type": "relay-diag",
                                                "host": { "running": false, "lastError": "native_streamer_inactive" },
                                                "relay": { "sentPkts": 0, "sentKf": 0, "waitingKf": true }
                                            }).to_string(),
                                        );
                                    }
                                    continue;
                                }
                                continue;
                            }
                            Some("answer") if is_native_viewer => {
                                if let Some(sdp) = val.get("sdp").and_then(|s| s.get("sdp")).and_then(|v| v.as_str()) {
                                    state.media_rtc.forward_answer(&peer_id, sdp.to_string());
                                    continue;
                                }
                            }
                            Some("ice-candidate") if is_native_viewer => {
                                if let Some(cand) = val.get("candidate").and_then(|c| c.get("candidate")).and_then(|v| v.as_str()) {
                                    if !cand.is_empty() {
                                        state.media_rtc.forward_candidate(&peer_id, cand.to_string());
                                    }
                                    continue;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                SignalingHub::route_message(&room, &peer_id, &role, &txt).await;
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    if let Some(rt) = relay_task {
        rt.abort();
    }
    send_task.abort();
    let orphaned_children = room.detach_peer(&peer_id);
    state.media_rtc.remove_peer(&peer_id);
    room.peers.remove(&peer_id);
    if role == "host" {
        state.hub.close_room(&room.room_id, "El host ha finalizado la transmisión.");
    } else {
        for child_id in orphaned_children {
            room.send_to(
                &child_id,
                serde_json::json!({
                    "type": "swarm-parent-left",
                    "parentId": peer_id
                })
                .to_string(),
            );
        }
        room.broadcast(
            &serde_json::json!({
                "type": "peer-left",
                "peerId": peer_id
            })
            .to_string(),
            None,
        );
    }
}

async fn api_capabilities(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    let cf_path = TunnelManager::find_cloudflared_binary();
    let caps = platform::system_capabilities(
        cf_path.is_some(),
        cf_path.map(|p| p.to_string_lossy().into_owned()),
        detect_lan_ip(),
    );
    let mut val = serde_json::to_value(&caps).unwrap_or_default();
    #[cfg(windows)]
    if let Ok(gpu) = platform::windows::gpu_pipeline::probe_gpu_capabilities() {
        val["gpu"] = serde_json::to_value(gpu).unwrap_or(serde_json::Value::Null);
    }
    Json(val).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeStreamStartRequest {
    kind: String, // "screen" | "window"
    hwnd: u64,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_bps: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeStreamConfigRequest {
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    bitrate_bps: Option<u32>,
}

async fn api_stream_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<NativeStreamStartRequest>,
) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    #[cfg(windows)]
    {
        use crate::platform::windows::gpu_pipeline::{CaptureTarget, LiveGpuStreamer};
        let target = if req.kind == "window" {
            CaptureTarget::Window(req.hwnd as isize)
        } else {
            CaptureTarget::Monitor(req.hwnd as isize)
        };
        match LiveGpuStreamer::start(target, req.width, req.height, req.fps, req.bitrate_bps) {
            Ok(streamer) => {
                let st = streamer.stats();
                state.opus.ensure_started(state.audio.clone());
                state.media_rtc.set_streamer(Some(Arc::new(streamer))).await;
                return Json(serde_json::json!({ "ok": true, "stats": st })).into_response();
            }
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "ok": false, "error": e })),
                )
                    .into_response();
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = req;
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(serde_json::json!({ "ok": false, "error": "Native GPU stream is Windows-only for now" })),
        )
            .into_response()
    }
}

async fn api_stream_stop(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    state.media_rtc.stop_streamer().await;
    Json(serde_json::json!({ "ok": true })).into_response()
}

async fn api_stream_stats(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    #[cfg(windows)]
    if let Some(s) = state.media_rtc.streamer().await {
        let mut st = serde_json::to_value(s.stats()).unwrap_or_default();
        let (max_rtt, worst_loss) = state.media_rtc.peer_net_summary();
        st["viewers"] = serde_json::json!(state.media_rtc.peer_count());
        st["viewerNames"] = serde_json::json!(state.media_rtc.peer_names());
        st["effectiveBitrateBps"] = serde_json::json!(state.media_rtc.effective_bitrate_bps());
        st["maxRttMs"] = serde_json::json!(max_rtt);
        st["worstLossPct"] = serde_json::json!((worst_loss * 100.0 * 10.0).round() / 10.0);
        if let Some(entry) = state.hub.rooms.iter().next() {
            let r = entry.value();
            st["directViewers"] = serde_json::json!(r.direct_host_viewer_count());
            st["swarmViewers"] = serde_json::json!(r.swarm_viewer_count());
            st["relayViewers"] = serde_json::json!(r.relay_viewer_count());
            st["maxDirectViewers"] = serde_json::json!(r.max_direct_viewers);
            st["maxRelayViewers"] = serde_json::json!(r.max_relay_viewers);
        }
        return Json(st).into_response();
    }
    Json(serde_json::json!({ "running": false, "viewers": 0 })).into_response()
}

async fn api_stream_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<NativeStreamConfigRequest>,
) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    #[cfg(windows)]
    if let Some(s) = state.media_rtc.streamer().await {
        s.update_config(req.width, req.height, req.fps, req.bitrate_bps);
        let (_, _, _, b) = s.config_snapshot();
        state.media_rtc.set_host_max_bitrate_bps(b);
        return Json(serde_json::json!({ "ok": true, "stats": s.stats() })).into_response();
    }
    let _ = req;
    Json(serde_json::json!({ "ok": false })).into_response()
}

async fn api_sources(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    match platform::list_sources() {
        Ok(list) => Json(serde_json::json!({ "sources": list })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn api_audio_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<AudioStartRequest>,
) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    let audio = state.audio.clone();
    let opus = state.opus.clone();
    match tokio::task::spawn_blocking(move || audio.start(req.target)).await {
        Ok(Ok(status)) => {
            if status.running {
                opus.ensure_started(state.audio.clone());
            }
            Json(status).into_response()
        },
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_audio_stop(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    state.opus.stop();
    state.audio.stop();
    Json(state.audio.status()).into_response()
}

async fn api_audio_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    Json(state.audio.status()).into_response()
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

async fn api_stream_preview_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    if !check_auth(&state, &headers, q.token.as_deref()) {
        return unauthorized();
    }
    ws.on_upgrade(move |mut socket| async move {
        #[cfg(windows)]
        {
            let Some(streamer) = state.media_rtc.streamer().await else {
                let _ = socket.close().await;
                return;
            };
            let mut vrx = streamer.subscribe();
            streamer.request_keyframe();
            let mut waited_kf = false;
            let (tx, mut rx) = mpsc::channel::<Vec<u8>>(12);

            let fwd = tokio::spawn(async move {
                loop {
                    let pkt = match vrx.recv().await {
                        Ok(p) => p,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            waited_kf = false;
                            streamer.request_keyframe();
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    };
                    if !waited_kf {
                        if !pkt.is_keyframe {
                            streamer.request_keyframe();
                            continue;
                        }
                        waited_kf = true;
                    }
                    let mut buf = Vec::with_capacity(9 + pkt.data.len());
                    buf.push(if pkt.is_keyframe { 1u8 } else { 0u8 });
                    buf.extend_from_slice(&pkt.pts_us.to_le_bytes());
                    buf.extend_from_slice(&pkt.data);
                    match tx.try_send(buf) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            waited_kf = false;
                            streamer.request_keyframe();
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => break,
                    }
                }
            });

            loop {
                tokio::select! {
                    Some(bin) = rx.recv() => {
                        if socket.send(Message::Binary(bin.into())).await.is_err() {
                            break;
                        }
                    }
                    inc = socket.recv() => {
                        match inc {
                            Some(Ok(Message::Close(_))) | None => break,
                            _ => {}
                        }
                    }
                }
            }
            fwd.abort();
        }
        #[cfg(not(windows))]
        {
            let _ = state;
            let _ = socket.close().await;
        }
    })
}

async fn api_audio_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    if !check_auth(&state, &headers, q.token.as_deref()) {
        return unauthorized();
    }
    let mut rx = state.audio.subscribe();
    ws.on_upgrade(move |mut socket| async move {
        while let Ok(chunk) = rx.recv().await {
            if socket.send(Message::Binary(chunk.pcm_f32_le.into())).await.is_err() {
                break;
            }
        }
    })
}

async fn api_room_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RoomCreateRequest>,
) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    let turn_cfg = req
        .turn_url
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .map(|url| TurnConfig {
            url: url.clone(),
            username: req.turn_username.clone().unwrap_or_default(),
            credential: req.turn_credential.clone().unwrap_or_default(),
            rest_secret: req.turn_rest_secret.clone().filter(|s| !s.trim().is_empty()),
            force_relay: req.force_turn_relay.unwrap_or(false),
        });
    state.media_rtc.set_turn_config(turn_cfg).await;
    if let Some(b) = req.stream_bitrate_bps {
        state.media_rtc.set_host_max_bitrate_bps(b);
    }

    let prefer_tunnel = req.prefer_tunnel.unwrap_or(true);
    let mut public_url = state.tunnel.state().public_url;
    if prefer_tunnel && public_url.is_none() {
        if let Ok(t) = state.tunnel.start_quick_tunnel(state.media_port).await {
            public_url = t.public_url;
        }
    }
    let lan_ip = detect_lan_ip();
    let info = state
        .hub
        .create_room(req, state.media_port, lan_ip.as_deref(), public_url.as_deref())
        .await;
    Json(info).into_response()
}

async fn api_room_close(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    state.media_rtc.stop_streamer().await;
    state.media_rtc.set_turn_config(None).await;
    state.hub.close_all("El host ha cerrado la transmisión.");
    state.opus.stop();
    state.audio.stop();
    state.tunnel.stop().await;
    Json(serde_json::json!({ "ok": true })).into_response()
}

async fn api_room_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    let lan_ip = detect_lan_ip();
    let public_url = state.tunnel.state().public_url;
    let info = state
        .hub
        .active_room_info(state.media_port, lan_ip.as_deref(), public_url.as_deref())
        .await;
    Json(serde_json::json!({ "room": info })).into_response()
}

async fn api_tunnel_start(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    match state.tunnel.start_quick_tunnel(state.media_port).await {
        Ok(st) => Json(st).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e, "state": state.tunnel.state() }))).into_response(),
    }
}

async fn api_tunnel_stop(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    state.tunnel.stop().await;
    Json(state.tunnel.state()).into_response()
}

async fn api_tunnel_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !check_auth(&state, &headers, None) {
        return unauthorized();
    }
    Json(state.tunnel.state()).into_response()
}
