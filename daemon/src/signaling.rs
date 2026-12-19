//! Embedded P2P WebRTC signaling room manager.
//! Zero video/audio bytes ever pass through this hub — only tiny SDP/ICE JSON messages.

use crate::types::{RoomCreateRequest, RoomInfo};
use crate::utils::{constant_time_eq, generate_room_id, generate_token, now_ms};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, RwLock};

/// Maximum direct `str0m` NVENC UDP connections served straight from the host GPU.
/// Additional viewers automatically attach to a healthy ready viewer forming a self-healing P2P swarm tree.
pub const HOST_DIRECT_LIMIT: usize = 6;
/// Maximum downstream viewers each peer may relay to (exponential scaling: 6 -> 24 -> 78 -> ...).
pub const MAX_CHILDREN_PER_VIEWER: usize = 3;
/// Hard anti-DoS cap on total peers per room.
pub const MAX_ROOM_PEERS: usize = 100;
/// Burst rate-limit: max viewer WebSocket joins allowed within the sliding window.
pub const WS_RATE_LIMIT_MAX: usize = 20;
pub const WS_RATE_LIMIT_WINDOW_SECS: u64 = 10;

#[derive(Debug, Clone, Default)]
pub struct SwarmNode {
    pub is_direct: bool,
    pub is_relay: bool,
    pub stream_ready: bool,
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
    pub host_name: String,
    pub profile: RwLock<String>,
    pub source_title: RwLock<String>,
    pub preview_jpeg: RwLock<Option<Vec<u8>>>,
    pub created_at_ms: u64,
    pub peers: DashMap<String, PeerConn>,
    pub swarm_nodes: DashMap<String, SwarmNode>,
    pub join_times: Mutex<VecDeque<Instant>>,
}

impl SignalingRoom {
    /// Anti-DoS guard: enforces a sliding-window join rate limit and a hard room peer cap.
    pub fn check_join_rate_limit(&self) -> Result<(), &'static str> {
        if self.peers.len() >= MAX_ROOM_PEERS {
            return Err("room_full");
        }
        let now = Instant::now();
        let window = Duration::from_secs(WS_RATE_LIMIT_WINDOW_SECS);
        let mut times = self.join_times.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(front) = times.front() {
            if now.duration_since(*front) > window {
                times.pop_front();
            } else {
                break;
            }
        }
        if times.len() >= WS_RATE_LIMIT_MAX {
            return Err("rate_limited");
        }
        times.push_back(now);
        Ok(())
    }

    pub fn direct_host_viewer_count(&self) -> usize {
        self.swarm_nodes
            .iter()
            .filter(|e| e.value().is_direct && !e.value().is_relay)
            .count()
    }

    pub fn swarm_viewer_count(&self) -> usize {
        self.swarm_nodes
            .iter()
            .filter(|e| !e.value().is_direct && !e.value().is_relay && e.value().parent_peer_id.is_some())
            .count()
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

    /// Assigns a joining (or re-attaching) viewer either a direct host slot or a healthy ready parent viewer.
    /// Returns `(is_direct, parent_peer_id, depth)`.
    pub fn assign_swarm_slot(&self, peer_id: &str) -> (bool, Option<String>, u32) {
        // Ensure any previous parent link is removed first (safe on reattach).
        if let Some(old_parent) = self.swarm_nodes.get(peer_id).and_then(|n| n.parent_peer_id.clone()) {
            if let Some(mut pn) = self.swarm_nodes.get_mut(&old_parent) {
                pn.children.retain(|c| c != peer_id);
            }
        }

        // Preserve existing children if re-attaching
        let existing_children = self
            .swarm_nodes
            .get(peer_id)
            .map(|n| n.children.clone())
            .unwrap_or_default();

        let direct_count = self
            .swarm_nodes
            .iter()
            .filter(|e| e.key() != peer_id && e.value().is_direct && !e.value().is_relay)
            .count();

        if direct_count < HOST_DIRECT_LIMIT {
            self.swarm_nodes.insert(
                peer_id.to_string(),
                SwarmNode {
                    is_direct: true,
                    is_relay: false,
                    stream_ready: false,
                    depth: 0,
                    parent_peer_id: None,
                    children: existing_children,
                },
            );
            return (true, None, 0);
        }

        // Choose shallowest ready parent with free child slots; prefer WebRTC peers over HTTPS relay peers.
        let mut best: Option<(String, u32, bool, usize)> = None;
        for entry in self.swarm_nodes.iter() {
            let cid = entry.key();
            let node = entry.value();
            if cid == peer_id {
                continue;
            }
            if !self.peers.contains_key(cid) {
                continue;
            }
            if !node.stream_ready {
                continue;
            }
            if node.children.len() >= MAX_CHILDREN_PER_VIEWER {
                continue;
            }
            if self.is_descendant_or_self(peer_id, cid) {
                continue;
            }
            let key = (node.depth, node.is_relay, node.children.len());
            let is_better = match &best {
                None => true,
                Some((_, bd, br, bc)) => key < (*bd, *br, *bc),
            };
            if is_better {
                best = Some((cid.clone(), node.depth, node.is_relay, node.children.len()));
            }
        }

        if let Some((parent_id, parent_depth, _, _)) = best {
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
                    depth,
                    parent_peer_id: Some(parent_id.clone()),
                    children: existing_children,
                },
            );
            return (false, Some(parent_id), depth);
        }

        // Graceful fallback if no ready parent exists yet so no viewer is ever stuck on black screen.
        self.swarm_nodes.insert(
            peer_id.to_string(),
            SwarmNode {
                is_direct: true,
                is_relay: false,
                stream_ready: false,
                depth: 0,
                parent_peer_id: None,
                children: existing_children,
            },
        );
        (true, None, 0)
    }

    pub fn mark_stream_ready(&self, peer_id: &str) {
        if let Some(mut node) = self.swarm_nodes.get_mut(peer_id) {
            node.stream_ready = true;
        }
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
            node.parent_peer_id = None;
            node.depth = 0;
        }
    }

    /// Removes a peer from the swarm tree and returns IDs of orphaned children that must re-attach.
    pub fn detach_peer(&self, peer_id: &str) -> Vec<String> {
        let Some((_, node)) = self.swarm_nodes.remove(peer_id) else {
            return Vec::new();
        };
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
        // Close any previous room so the host always owns a single clean active share
        self.close_all("El host ha iniciado una nueva transmisión.");

        let room_id = generate_room_id();
        let join_token = generate_token(16);
        let host_token = generate_token(24);
        let host_name = req.host_name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Host".to_string());
        let profile = req.profile.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "auto".to_string());
        let source_title = req.source_title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Pantalla".to_string());
        let created_at_ms = now_ms();

        let room = Arc::new(SignalingRoom {
            room_id: room_id.clone(),
            join_token: join_token.clone(),
            host_token: host_token.clone(),
            host_name: host_name.clone(),
            profile: RwLock::new(profile.clone()),
            source_title: RwLock::new(source_title.clone()),
            preview_jpeg: RwLock::new(None),
            created_at_ms,
            peers: DashMap::new(),
            swarm_nodes: DashMap::new(),
            join_times: Mutex::new(VecDeque::new()),
        });
        self.rooms.insert(room_id.clone(), room);

        Self::format_room_info(
            &room_id,
            &join_token,
            &host_token,
            &host_name,
            &profile,
            &source_title,
            media_port,
            lan_ip,
            public_url,
            0,
            created_at_ms,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn format_room_info(
        room_id: &str,
        join_token: &str,
        host_token: &str,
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
        let public_ws_url = public_url.map(|u| format!("{}/ws", u.replacen("https://", "wss://", 1)));
        let base_watch = public_url
            .map(|u| u.to_string())
            .or_else(|| lan_ip.map(|ip| format!("http://{}:{}", ip, media_port)))
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", media_port));
        let watch_url = format!("{}/watch?room={}&token={}", base_watch, room_id, join_token);

        RoomInfo {
            room_id: room_id.to_string(),
            join_token: join_token.to_string(),
            host_token: host_token.to_string(),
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

    #[tokio::test]
    async fn room_creation_and_token_validation() {
        let hub = SignalingHub::new();
        let info = hub
            .create_room(
                RoomCreateRequest {
                    host_name: Some("Tester".to_string()),
                    profile: Some("game".to_string()),
                    source_title: Some("Monitor 1".to_string()),
                    prefer_tunnel: Some(false),
                },
                8765,
                Some("192.168.1.10"),
                None,
            )
            .await;

        assert!(hub.validate_join(&info.room_id, &info.host_token, "host").is_some());
        assert!(hub.validate_join(&info.room_id, &info.join_token, "host").is_none());
        assert!(hub.validate_join(&info.room_id, &info.join_token, "viewer").is_some());
        assert!(hub.validate_join(&info.room_id, "wrong-token", "viewer").is_none());
    }

    #[tokio::test]
    async fn swarm_tree_assigns_overflow_and_reattaches() {
        let hub = SignalingHub::new();
        let info = hub
            .create_room(
                RoomCreateRequest {
                    host_name: Some("Host".to_string()),
                    profile: Some("game".to_string()),
                    source_title: Some("Monitor 1".to_string()),
                    prefer_tunnel: Some(false),
                },
                8765,
                Some("192.168.1.10"),
                None,
            )
            .await;
        let room = hub.rooms.get(&info.room_id).unwrap().clone();

        // Insert 6 direct viewers and mark them ready
        for i in 0..HOST_DIRECT_LIMIT {
            let pid = format!("v{i}");
            let (tx, _rx) = mpsc::unbounded_channel();
            room.peers.insert(
                pid.clone(),
                PeerConn {
                    meta: PeerMeta {
                        peer_id: pid.clone(),
                        name: pid.clone(),
                        role: "viewer".to_string(),
                        codecs: vec!["H264".to_string()],
                    },
                    tx,
                },
            );
            let (is_direct, parent, depth) = room.assign_swarm_slot(&pid);
            assert!(is_direct, "viewer {i} should get a direct host slot");
            assert!(parent.is_none());
            assert_eq!(depth, 0);
            room.mark_stream_ready(&pid);
        }

        // 7th viewer must attach to one of the ready direct viewers (depth 1)
        let (tx7, _rx7) = mpsc::unbounded_channel();
        room.peers.insert(
            "v6".to_string(),
            PeerConn {
                meta: PeerMeta {
                    peer_id: "v6".to_string(),
                    name: "v6".to_string(),
                    role: "viewer".to_string(),
                    codecs: vec!["H264".to_string()],
                },
                tx: tx7,
            },
        );
        let (is_direct7, parent7, depth7) = room.assign_swarm_slot("v6");
        assert!(!is_direct7, "7th viewer should attach to swarm tree");
        let p_id = parent7.expect("7th viewer should have a parent");
        assert_eq!(depth7, 1);

        // Detaching the parent returns the orphaned child so it can re-attach
        room.peers.remove(&p_id);
        let orphans = room.detach_peer(&p_id);
        assert_eq!(orphans, vec!["v6".to_string()]);
        assert_eq!(room.direct_host_viewer_count(), HOST_DIRECT_LIMIT - 1);

        // Re-attaching v6 now promotes it straight into the freed direct host slot
        let (is_direct_new, parent_new, depth_new) = room.assign_swarm_slot("v6");
        assert!(is_direct_new);
        assert!(parent_new.is_none());
        assert_eq!(depth_new, 0);
    }

    #[tokio::test]
    async fn ws_rate_limit_blocks_bursts() {
        let hub = SignalingHub::new();
        let info = hub
            .create_room(
                RoomCreateRequest {
                    host_name: Some("Host".to_string()),
                    profile: None,
                    source_title: None,
                    prefer_tunnel: Some(false),
                },
                8765,
                None,
                None,
            )
            .await;
        let room = hub.rooms.get(&info.room_id).unwrap().clone();
        for _ in 0..WS_RATE_LIMIT_MAX {
            assert!(room.check_join_rate_limit().is_ok());
        }
        assert_eq!(room.check_join_rate_limit(), Err("rate_limited"));
    }
}
