//! Embedded P2P WebRTC signaling room manager.
//! Zero video/audio bytes pass through this hub in P2P mode — only tiny SDP/ICE JSON messages.
//! Features:
//! - Dynamic host direct viewer limit based on upload budget & stream bitrate (protects home uplinks)
//! - Burst-safe swarm queue (simultaneous joins wait for a healthy parent instead of slamming host)
//! - Health-scored swarm parent selection (excludes Relay peers whenever WebRTC parents exist)
//! - Per-IP sliding-window rate limiting + hard room peer cap + relay viewer cap
//! - Separate `preview_token` so cached link previews never expose the live `join_token`

use crate::turn_client::TurnConfig;
use crate::types::{RoomCreateRequest, RoomInfo};
use crate::utils::{constant_time_eq, generate_room_id, generate_token, now_ms};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, RwLock};

/// Conservative default direct host connections (3 * ~10 Mbps = 30 Mbps max upload).
/// Additional viewers form a self-healing P2P swarm tree.
pub const DEFAULT_HOST_DIRECT_LIMIT: usize = 3;
/// Maximum simultaneous HTTPS/WSS Relay viewers to protect home upload and free tunnels.
pub const DEFAULT_MAX_RELAY_VIEWERS: usize = 2;
/// Maximum downstream viewers each peer may relay to (exponential scaling: 3 -> 12 -> 39 -> ...).
pub const MAX_CHILDREN_PER_VIEWER: usize = 3;
/// Hard anti-DoS cap on total peers per room.
pub const MAX_ROOM_PEERS: usize = 100;
/// Per-IP sliding-window join rate limit (prevents one looping client from blocking other viewers).
pub const WS_RATE_LIMIT_PER_IP_MAX: usize = 8;
pub const WS_RATE_LIMIT_WINDOW_SECS: u64 = 10;

pub fn compute_effective_direct_limit(
    upload_budget_mbps: u32,
    stream_bitrate_bps: u32,
    configured_max_direct: usize,
) -> usize {
    let hard_cap = configured_max_direct.clamp(1, 16);
    if upload_budget_mbps == 0 {
        return hard_cap;
    }
    let budget_bps = (upload_budget_mbps as u64) * 1_000_000;
    let per_viewer_bps = (stream_bitrate_bps.max(1_000_000)) as u64;
    let fit = (budget_bps / per_viewer_bps).max(1) as usize;
    fit.min(hard_cap)
}

#[derive(Debug, Clone, Default)]
pub struct SwarmNode {
    pub is_direct: bool,
    pub is_relay: bool,
    pub stream_ready: bool,
    pub queued: bool,
    pub can_relay: bool,
    pub rtt_ms: Option<f64>,
    pub loss_pct: f32,
    pub depth: u32,
    pub parent_peer_id: Option<String>,
    pub children: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerMeta {
    pub peer_id: String,
    pub name: String,
    pub role: String, // "host" | "viewer"
    pub codecs: Vec<String>,
}

pub struct PeerConn {
    pub meta: PeerMeta,
    pub tx: mpsc::UnboundedSender<String>,
}

pub struct SignalingRoom {
    pub room_id: String,
    pub join_token: String,
    pub host_token: String,
    pub preview_token: String,
    pub host_name: String,
    pub profile: RwLock<String>,
    pub source_title: RwLock<String>,
    pub preview_jpeg: RwLock<Option<Vec<u8>>>,
    pub created_at_ms: u64,
    pub max_direct_viewers: usize,
    pub max_relay_viewers: usize,
    pub relay_active: AtomicUsize,
    pub turn_config: Option<TurnConfig>,
    pub peers: DashMap<String, PeerConn>,
    pub swarm_nodes: DashMap<String, SwarmNode>,
    pub join_times_by_ip: DashMap<String, Mutex<VecDeque<Instant>>>,
}

impl SignalingRoom {
    /// Anti-DoS guard: enforces per-IP sliding-window rate limit + hard room peer cap.
    pub fn check_join_rate_limit_for_ip(&self, ip_key: &str) -> Result<(), &'static str> {
        if self.peers.len() >= MAX_ROOM_PEERS {
            return Err("room_full");
        }
        let now = Instant::now();
        let window = Duration::from_secs(WS_RATE_LIMIT_WINDOW_SECS);
        let entry = self
            .join_times_by_ip
            .entry(ip_key.to_string())
            .or_insert_with(|| Mutex::new(VecDeque::new()));
        let mut times = entry.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(front) = times.front() {
            if now.duration_since(*front) > window {
                times.pop_front();
            } else {
                break;
            }
        }
        if times.len() >= WS_RATE_LIMIT_PER_IP_MAX {
            return Err("rate_limited");
        }
        times.push_back(now);
        Ok(())
    }

    pub fn public_ice_config_json(&self) -> (serde_json::Value, &'static str) {
        let mut servers = vec![
            serde_json::json!({ "urls": "stun:stun.l.google.com:19302" }),
            serde_json::json!({ "urls": "stun:stun1.l.google.com:19302" }),
            serde_json::json!({ "urls": "stun:stun.cloudflare.com:3478" }),
        ];
        let mut policy = "all";
        if let Some(ref tc) = self.turn_config {
            if tc.is_valid() {
                if let Some(udp_url) = crate::turn_client::normalize_udp_turn_url(&tc.url) {
                    let (user, cred) = tc.resolve_credentials(3600);
                    let mut entry = serde_json::json!({ "urls": udp_url });
                    if !user.is_empty() {
                        entry["username"] = serde_json::Value::String(user);
                    }
                    if !cred.is_empty() {
                        entry["credential"] = serde_json::Value::String(cred);
                    }
                    servers.push(entry);
                    if tc.force_relay {
                        policy = "relay";
                    }
                }
            }
        }
        (serde_json::Value::Array(servers), policy)
    }

    pub fn try_acquire_relay_slot(&self, peer_id: &str) -> bool {
        if let Some(node) = self.swarm_nodes.get(peer_id) {
            if node.is_relay {
                return true;
            }
        }
        let cur = self.relay_active.load(Ordering::SeqCst);
        if cur >= self.max_relay_viewers {
            return false;
        }
        self.relay_active.fetch_add(1, Ordering::SeqCst);
        true
    }

    pub fn release_relay_slot(&self) {
        let prev = self.relay_active.load(Ordering::SeqCst);
        if prev > 0 {
            self.relay_active.store(prev - 1, Ordering::SeqCst);
        }
    }

    pub fn direct_host_viewer_count(&self) -> usize {
        self.swarm_nodes
            .iter()
            .filter(|e| e.value().is_direct && !e.value().is_relay && !e.value().queued)
            .count()
    }

    pub fn swarm_viewer_count(&self) -> usize {
        self.swarm_nodes
            .iter()
            .filter(|e| !e.value().is_direct && !e.value().is_relay && e.value().parent_peer_id.is_some())
            .count()
    }

    pub fn relay_viewer_count(&self) -> usize {
        self.swarm_nodes
            .iter()
            .filter(|e| e.value().is_relay)
            .count()
    }

    pub fn update_peer_health(&self, peer_id: &str, rtt_ms: Option<f64>, loss_pct: f32, can_relay: bool) {
        if let Some(mut node) = self.swarm_nodes.get_mut(peer_id) {
            node.rtt_ms = rtt_ms;
            node.loss_pct = loss_pct.clamp(0.0, 100.0);
            node.can_relay = can_relay;
        }
    }

    /// Returns true if `candidate_id` is `peer_id` or a descendant of `peer_id` (prevents relay cycles).
    fn is_descendant_or_self(&self, peer_id: &str, candidate_id: &str) -> bool {
        if peer_id == candidate_id {
            return true;
        }
        let mut visited = HashSet::new();
        let mut stack = vec![peer_id.to_string()];
        while let Some(curr) = stack.pop() {
            if !visited.insert(curr.clone()) {
                continue;
            }
            if let Some(node) = self.swarm_nodes.get(&curr) {
                for ch in &node.children {
                    if ch == candidate_id {
                        return true;
                    }
                    stack.push(ch.clone());
                }
            }
        }
        false
    }

    fn pick_best_parent(&self, peer_id: &str) -> Option<(String, u32)> {
        // First pass: ONLY non-Relay WebRTC ready nodes, scored by health, depth, and child count.
        let mut best_webrtc: Option<(String, u32, (u32, u8, u32, usize))> = None;
        let mut best_relay: Option<(String, u32, (u32, usize))> = None;

        for entry in self.swarm_nodes.iter() {
            let cid = entry.key();
            let node = entry.value();
            if cid == peer_id || !self.peers.contains_key(cid) || !node.stream_ready {
                continue;
            }
            if node.children.len() >= MAX_CHILDREN_PER_VIEWER {
                continue;
            }
            if self.is_descendant_or_self(peer_id, cid) {
                continue;
            }
            if node.is_relay {
                if node.can_relay {
                    let score = (node.depth, node.children.len());
                    if best_relay.as_ref().map_or(true, |(_, _, b)| score < *b) {
                        best_relay = Some((cid.clone(), node.depth, score));
                    }
                }
                continue;
            }
            let bad_health: u8 = if node.loss_pct >= 3.0 || node.rtt_ms.unwrap_or(0.0) >= 140.0 {
                2
            } else if node.loss_pct >= 1.0 || node.rtt_ms.unwrap_or(0.0) >= 80.0 {
                1
            } else {
                0
            };
            let rtt_bucket = (node.rtt_ms.unwrap_or(40.0).clamp(0.0, 2000.0) / 25.0) as u32;
            let score = (node.depth, bad_health, rtt_bucket, node.children.len());
            if best_webrtc.as_ref().map_or(true, |(_, _, b)| score < *b) {
                best_webrtc = Some((cid.clone(), node.depth, score));
            }
        }

        if let Some((id, d, _)) = best_webrtc {
            return Some((id, d));
        }
        best_relay.map(|(id, d, _)| (id, d))
    }

    /// Assigns a joining (or re-attaching) viewer a direct host slot, a healthy ready parent peer,
    /// OR returns `(false, None, 0)` (queued!) if the host is full and no parent is ready yet.
    /// Prevents simultaneous join bursts from overloading the host's upload link.
    pub fn assign_swarm_slot(&self, peer_id: &str) -> (bool, Option<String>, u32) {
        if let Some(old_parent) = self.swarm_nodes.get(peer_id).and_then(|n| n.parent_peer_id.clone()) {
            if let Some(mut pn) = self.swarm_nodes.get_mut(&old_parent) {
                pn.children.retain(|c| c != peer_id);
            }
        }
        let existing_children = self
            .swarm_nodes
            .get(peer_id)
            .map(|n| n.children.clone())
            .unwrap_or_default();

        let direct_count = self
            .swarm_nodes
            .iter()
            .filter(|e| e.key() != peer_id && e.value().is_direct && !e.value().is_relay && !e.value().queued)
            .count();

        if direct_count < self.max_direct_viewers {
            self.swarm_nodes.insert(
                peer_id.to_string(),
                SwarmNode {
                    is_direct: true,
                    is_relay: false,
                    stream_ready: false,
                    queued: false,
                    can_relay: true,
                    rtt_ms: None,
                    loss_pct: 0.0,
                    depth: 0,
                    parent_peer_id: None,
                    children: existing_children,
                },
            );
            return (true, None, 0);
        }

        if let Some((parent_id, parent_depth)) = self.pick_best_parent(peer_id) {
            let depth = parent_depth + 1;
            if let Some(mut pn) = self.swarm_nodes.get_mut(&parent_id) {
                if !pn.children.iter().any(|c| c == peer_id) {
                    pn.children.push(peer_id.to_string());
                }
            }
            self.swarm_nodes.insert(
                peer_id.to_string(),
                SwarmNode {
                    is_direct: false,
                    is_relay: false,
                    stream_ready: false,
                    queued: false,
                    can_relay: true,
                    rtt_ms: None,
                    loss_pct: 0.0,
                    depth,
                    parent_peer_id: Some(parent_id.clone()),
                    children: existing_children,
                },
            );
            return (false, Some(parent_id), depth);
        }

        // Burst protection: queue this viewer until an active peer reports `stream-ready` or a direct slot opens.
        self.swarm_nodes.insert(
            peer_id.to_string(),
            SwarmNode {
                is_direct: false,
                is_relay: false,
                stream_ready: false,
                queued: true,
                can_relay: false,
                rtt_ms: None,
                loss_pct: 0.0,
                depth: 0,
                parent_peer_id: None,
                children: existing_children,
            },
        );
        (false, None, 0)
    }

    /// Marks peer stream ready and returns queued peer IDs that can now attach to a healthy parent.
    pub fn mark_stream_ready(&self, peer_id: &str) -> Vec<(String, String, u32)> {
        if let Some(mut node) = self.swarm_nodes.get_mut(peer_id) {
            node.stream_ready = true;
        }
        let queued_ids: Vec<String> = self
            .swarm_nodes
            .iter()
            .filter(|e| e.value().queued && e.key() != peer_id)
            .map(|e| e.key().clone())
            .collect();
        let mut attached = Vec::new();
        for qid in queued_ids {
            let (is_direct, parent_opt, depth) = self.assign_swarm_slot(&qid);
            if !is_direct {
                if let Some(pid) = parent_opt {
                    attached.push((qid, pid, depth));
                }
            }
        }
        attached
    }

    pub fn mark_peer_relay_mode(&self, peer_id: &str) {
        let existing_parent = self.swarm_nodes.get(peer_id).and_then(|n| n.parent_peer_id.clone());
        if let Some(pid) = existing_parent {
            if let Some(mut pn) = self.swarm_nodes.get_mut(&pid) {
                pn.children.retain(|c| c != peer_id);
            }
        }
        if let Some(mut node) = self.swarm_nodes.get_mut(peer_id) {
            node.is_direct = false;
            node.is_relay = true;
            node.queued = false;
            node.can_relay = false;
            node.parent_peer_id = None;
            node.depth = 0;
        }
    }

    /// Removes a peer from the swarm tree and returns IDs of orphaned children that must re-attach.
    pub fn detach_peer(&self, peer_id: &str) -> Vec<String> {
        let Some((_, node)) = self.swarm_nodes.remove(peer_id) else {
            return Vec::new();
        };
        if node.is_relay {
            let prev = self.relay_active.load(Ordering::SeqCst);
            if prev > 0 {
                self.relay_active.store(prev - 1, Ordering::SeqCst);
            }
        }
        if let Some(pid) = node.parent_peer_id {
            if let Some(mut pn) = self.swarm_nodes.get_mut(&pid) {
                pn.children.retain(|c| c != peer_id);
            }
        }
        let mut orphaned = Vec::new();
        for child_id in node.children {
            if let Some(mut cn) = self.swarm_nodes.get_mut(&child_id) {
                if cn.parent_peer_id.as_deref() == Some(peer_id) {
                    cn.parent_peer_id = None;
                    orphaned.push(child_id);
                }
            }
        }
        orphaned
    }

    pub fn send_to(&self, peer_id: &str, json: String) -> bool {
        if let Some(p) = self.peers.get(peer_id) {
            return p.tx.send(json).is_ok();
        }
        false
    }

    pub fn broadcast(&self, json: &str, except: Option<&str>) {
        for entry in self.peers.iter() {
            if let Some(ex) = except {
                if entry.key() == ex {
                    continue;
                }
            }
            let _ = entry.value().tx.send(json.to_string());
        }
    }

    pub fn peer_list(&self) -> Vec<PeerMeta> {
        self.peers.iter().map(|e| e.value().meta.clone()).collect()
    }

    pub fn viewer_count(&self) -> usize {
        self.peers
            .iter()
            .filter(|e| e.value().meta.role == "viewer")
            .count()
    }

    pub fn find_host_id(&self) -> Option<String> {
        self.peers
            .iter()
            .find(|e| e.value().meta.role == "host")
            .map(|e| e.key().clone())
    }
}

pub struct SignalingHub {
    pub rooms: DashMap<String, Arc<SignalingRoom>>,
}

impl SignalingHub {
    pub fn new() -> Self {
        Self {
            rooms: DashMap::new(),
        }
    }

    pub async fn create_room(
        &self,
        req: RoomCreateRequest,
        media_port: u16,
        lan_ip: Option<&str>,
        public_url: Option<&str>,
    ) -> RoomInfo {
        self.close_all("El host ha iniciado una nueva transmisión.");

        let room_id = generate_room_id();
        let join_token = generate_token(16);
        let host_token = generate_token(24);
        let preview_token = generate_token(12);
        let host_name = req.host_name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Host".to_string());
        let profile = req.profile.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "auto".to_string());
        let source_title = req.source_title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Pantalla".to_string());
        let created_at_ms = now_ms();

        let configured_direct = req.max_direct_viewers.unwrap_or(DEFAULT_HOST_DIRECT_LIMIT);
        let max_direct_viewers = compute_effective_direct_limit(
            req.upload_budget_mbps.unwrap_or(0),
            req.stream_bitrate_bps.unwrap_or(10_000_000),
            configured_direct,
        );
        let max_relay_viewers = req.max_relay_viewers.unwrap_or(DEFAULT_MAX_RELAY_VIEWERS).clamp(0, 20);

        let turn_config = req
            .turn_url
            .filter(|s| !s.trim().is_empty())
            .map(|url| TurnConfig {
                url,
                username: req.turn_username.unwrap_or_default(),
                credential: req.turn_credential.unwrap_or_default(),
                rest_secret: req.turn_rest_secret.filter(|s| !s.trim().is_empty()),
                force_relay: req.force_turn_relay.unwrap_or(false),
            });

        let effective_public = req
            .custom_watch_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
            .map(|s| s.trim_end_matches('/'))
            .or(public_url);

        let room = Arc::new(SignalingRoom {
            room_id: room_id.clone(),
            join_token: join_token.clone(),
            host_token: host_token.clone(),
            preview_token: preview_token.clone(),
            host_name: host_name.clone(),
            profile: RwLock::new(profile.clone()),
            source_title: RwLock::new(source_title.clone()),
            preview_jpeg: RwLock::new(None),
            created_at_ms,
            max_direct_viewers,
            max_relay_viewers,
            relay_active: AtomicUsize::new(0),
            turn_config,
            peers: DashMap::new(),
            swarm_nodes: DashMap::new(),
            join_times_by_ip: DashMap::new(),
        });
        self.rooms.insert(room_id.clone(), room);

        Self::format_room_info(
            &room_id,
            &join_token,
            &host_token,
            &preview_token,
            &host_name,
            &profile,
            &source_title,
            media_port,
            lan_ip,
            effective_public,
            0,
            created_at_ms,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn format_room_info(
        room_id: &str,
        join_token: &str,
        host_token: &str,
        preview_token: &str,
        host_name: &str,
        profile: &str,
        source_title: &str,
        media_port: u16,
        lan_ip: Option<&str>,
        public_url: Option<&str>,
        viewer_count: usize,
        created_at_ms: u64,
    ) -> RoomInfo {
        let local_ws_url = format!("ws://127.0.0.1:{}/ws", media_port);
        let lan_ws_url = lan_ip.map(|ip| format!("ws://{}:{}/ws", ip, media_port));
        let public_ws_url = public_url.map(|u| {
            format!(
                "{}/ws",
                u.trim_end_matches('/')
                    .replacen("https://", "wss://", 1)
                    .replacen("http://", "ws://", 1)
            )
        });
        let base_watch = public_url
            .map(|u| u.trim_end_matches('/').to_string())
            .or_else(|| lan_ip.map(|ip| format!("http://{}:{}", ip, media_port)))
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", media_port));
        let watch_url = format!("{}/watch?room={}&token={}", base_watch, room_id, join_token);

        RoomInfo {
            room_id: room_id.to_string(),
            join_token: join_token.to_string(),
            host_token: host_token.to_string(),
            preview_token: preview_token.to_string(),
            host_name: host_name.to_string(),
            profile: profile.to_string(),
            source_title: source_title.to_string(),
            local_ws_url,
            lan_ws_url,
            public_ws_url,
            watch_url,
            viewer_count,
            created_at_ms,
        }
    }

    pub async fn active_room_info(
        &self,
        media_port: u16,
        lan_ip: Option<&str>,
        public_url: Option<&str>,
    ) -> Option<RoomInfo> {
        let entry = self.rooms.iter().next()?;
        let r = entry.value().clone();
        let profile = r.profile.read().await.clone();
        let source_title = r.source_title.read().await.clone();
        Some(Self::format_room_info(
            &r.room_id,
            &r.join_token,
            &r.host_token,
            &r.preview_token,
            &r.host_name,
            &profile,
            &source_title,
            media_port,
            lan_ip,
            public_url,
            r.viewer_count(),
            r.created_at_ms,
        ))
    }

    pub fn validate_join(&self, room_id: &str, token: &str, role: &str) -> Option<Arc<SignalingRoom>> {
        let room = self.rooms.get(room_id)?.clone();
        if role == "host" {
            if constant_time_eq(&room.host_token, token) {
                return Some(room);
            }
            return None;
        }
        if constant_time_eq(&room.join_token, token) || constant_time_eq(&room.host_token, token) {
            return Some(room);
        }
        None
    }

    /// Validates `/preview.jpg` strictly against the ephemeral `preview_token` (or `host_token`),
    /// so cached `og:image` requests never contain the live `join_token`.
    pub fn validate_preview(&self, room_id: &str, token: &str) -> Option<Arc<SignalingRoom>> {
        let room = self.rooms.get(room_id)?.clone();
        if constant_time_eq(&room.preview_token, token) || constant_time_eq(&room.host_token, token) {
            return Some(room);
        }
        None
    }

    pub fn close_room(&self, room_id: &str, reason: &str) {
        if let Some((_, room)) = self.rooms.remove(room_id) {
            let msg = serde_json::json!({
                "type": "room-closed",
                "reason": reason
            })
            .to_string();
            room.broadcast(&msg, None);
        }
    }

    pub fn close_all(&self, reason: &str) {
        let ids: Vec<String> = self.rooms.iter().map(|e| e.key().clone()).collect();
        for id in ids {
            self.close_room(&id, reason);
        }
    }

    pub async fn route_message(room: &SignalingRoom, from_id: &str, from_role: &str, raw: &str) {
        let Ok(mut val) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        let Some(msg_type) = val.get("type").and_then(|v| v.as_str()).map(|s| s.to_string()) else {
            return;
        };

        match msg_type.as_str() {
            "ping" => {
                let ts = val.get("ts").cloned().unwrap_or(Value::Null);
                room.send_to(from_id, serde_json::json!({ "type": "pong", "ts": ts }).to_string());
            }
            "offer" | "answer" | "ice-candidate" | "swarm-offer" | "swarm-answer" | "swarm-ice" => {
                val["from"] = Value::String(from_id.to_string());
                let serialized = val.to_string();
                if let Some(target) = val.get("to").and_then(|v| v.as_str()) {
                    room.send_to(target, serialized);
                } else if from_role == "viewer" && !msg_type.starts_with("swarm-") {
                    if let Some(host_id) = room.find_host_id() {
                        room.send_to(&host_id, serialized);
                    }
                }
            }
            "codec-caps" => {
                if let Some(arr) = val.get("codecs").and_then(|v| v.as_array()) {
                    let codecs: Vec<String> = arr
                        .iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect();
                    if let Some(mut peer) = room.peers.get_mut(from_id) {
                        peer.meta.codecs = codecs.clone();
                    }
                    if let Some(host_id) = room.find_host_id() {
                        room.send_to(
                            &host_id,
                            serde_json::json!({
                                "type": "codec-caps",
                                "from": from_id,
                                "codecs": codecs
                            })
                            .to_string(),
                        );
                    }
                }
            }
            "profile-changed" if from_role == "host" => {
                if let Some(p) = val.get("profile").and_then(|v| v.as_str()) {
                    *room.profile.write().await = p.to_string();
                    room.broadcast(
                        &serde_json::json!({ "type": "profile-changed", "profile": p }).to_string(),
                        Some(from_id),
                    );
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_req() -> RoomCreateRequest {
        RoomCreateRequest {
            host_name: Some("Host".to_string()),
            profile: Some("game".to_string()),
            source_title: Some("Monitor 1".to_string()),
            prefer_tunnel: Some(false),
            stream_bitrate_bps: Some(10_000_000),
            max_width: Some(1920),
            max_height: Some(1080),
            max_fps: Some(60),
            upload_budget_mbps: None,
            max_direct_viewers: None,
            max_relay_viewers: None,
            custom_watch_base_url: None,
            turn_url: None,
            turn_username: None,
            turn_credential: None,
            turn_rest_secret: None,
            force_turn_relay: None,
        }
    }

    fn insert_peer(room: &SignalingRoom, pid: &str) {
        let (tx, _rx) = mpsc::unbounded_channel();
        room.peers.insert(
            pid.to_string(),
            PeerConn {
                meta: PeerMeta {
                    peer_id: pid.to_string(),
                    name: pid.to_string(),
                    role: "viewer".to_string(),
                    codecs: vec!["H264".to_string()],
                },
                tx,
            },
        );
    }

    #[tokio::test]
    async fn room_creation_and_token_isolation() {
        let hub = SignalingHub::new();
        let info = hub.create_room(empty_req(), 8765, Some("192.168.1.10"), None).await;

        assert!(hub.validate_join(&info.room_id, &info.host_token, "host").is_some());
        assert!(hub.validate_join(&info.room_id, &info.join_token, "host").is_none());
        assert!(hub.validate_join(&info.room_id, &info.join_token, "viewer").is_some());
        // Preview token MUST NOT grant viewer join access, and join_token MUST NOT match preview endpoint
        assert!(hub.validate_join(&info.room_id, &info.preview_token, "viewer").is_none());
        assert!(hub.validate_preview(&info.room_id, &info.preview_token).is_some());
        assert!(hub.validate_preview(&info.room_id, &info.join_token).is_none());
    }

    #[tokio::test]
    async fn swarm_tree_burst_queues_then_attaches_healthiest_non_relay_parent() {
        let hub = SignalingHub::new();
        let info = hub.create_room(empty_req(), 8765, Some("192.168.1.10"), None).await;
        let room = hub.rooms.get(&info.room_id).unwrap().clone();

        // Fill default direct slots WITHOUT marking ready yet -> burst viewer must queue!
        for i in 0..DEFAULT_HOST_DIRECT_LIMIT {
            let pid = format!("v{i}");
            insert_peer(&room, &pid);
            let (is_direct, parent, _) = room.assign_swarm_slot(&pid);
            assert!(is_direct);
            assert!(parent.is_none());
        }
        insert_peer(&room, "v_burst");
        let (d_b, p_b, _) = room.assign_swarm_slot("v_burst");
        assert!(!d_b && p_b.is_none(), "burst viewer must be queued, not slammed onto host");

        // Mark v0 unhealthy (high loss) and v1 healthy -> queued viewer should attach to v1!
        room.update_peer_health("v0", Some(200.0), 8.0, true);
        room.update_peer_health("v1", Some(18.0), 0.1, true);
        let _ = room.mark_stream_ready("v0");
        let attached = room.mark_stream_ready("v1");
        assert!(attached.is_empty(), "v_burst already attached when v0 became ready");

        // Now add v_next: must prefer healthy v1 over high-loss v0!
        insert_peer(&room, "v_next");
        let (d_n, p_n, depth_n) = room.assign_swarm_slot("v_next");
        assert!(!d_n);
        assert_eq!(p_n.as_deref(), Some("v1"));
        assert_eq!(depth_n, 1);

        // Detach v1 -> returns v_next as orphan, promotes into freed direct slot
        room.peers.remove("v1");
        let orphans = room.detach_peer("v1");
        assert_eq!(orphans, vec!["v_next".to_string()]);
        let (d_re, _, _) = room.assign_swarm_slot("v_next");
        assert!(d_re);
    }

    #[tokio::test]
    async fn per_ip_rate_limit_does_not_block_other_ips() {
        let hub = SignalingHub::new();
        let info = hub.create_room(empty_req(), 8765, None, None).await;
        let room = hub.rooms.get(&info.room_id).unwrap().clone();
        for _ in 0..WS_RATE_LIMIT_PER_IP_MAX {
            assert!(room.check_join_rate_limit_for_ip("203.0.113.1").is_ok());
        }
        assert_eq!(room.check_join_rate_limit_for_ip("203.0.113.1"), Err("rate_limited"));
        // Different IP is completely unaffected!
        assert!(room.check_join_rate_limit_for_ip("198.51.100.7").is_ok());
    }

    #[test]
    fn upload_budget_computes_safe_direct_limit() {
        assert_eq!(compute_effective_direct_limit(25, 10_000_000, 6), 2);
        assert_eq!(compute_effective_direct_limit(8, 12_000_000, 6), 1);
        assert_eq!(compute_effective_direct_limit(0, 10_000_000, 3), 3);
    }
}
