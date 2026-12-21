//! Pure-Rust RFC 5766 TURN UDP client + coturn REST ephemeral HMAC-SHA1 credential helper.
//! Zero extra native deps; supports optional self-hosted coturn servers for strict symmetric NAT
//! traversal or host IP hiding (`force_relay = true`).

use base64::Engine;
use hmac::{Hmac, Mac};
use md5::{Digest as Md5Digest, Md5};
use sha1::Sha1;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tracing::{debug, info, warn};

const STUN_MAGIC: u32 = 0x2112A442;
const MSG_ALLOCATE_REQ: u16 = 0x0003;
const MSG_ALLOCATE_RESP: u16 = 0x0103;
const MSG_ALLOCATE_ERR: u16 = 0x0113;
const MSG_REFRESH_REQ: u16 = 0x0004;
const MSG_CREATE_PERM_REQ: u16 = 0x0008;
const MSG_SEND_IND: u16 = 0x0016;
const MSG_DATA_IND: u16 = 0x0017;

const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const ATTR_ERROR_CODE: u16 = 0x0009;
const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
const ATTR_DATA: u16 = 0x0013;
const ATTR_REALM: u16 = 0x0014;
const ATTR_NONCE: u16 = 0x0015;
const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
const ATTR_LIFETIME: u16 = 0x000D;

#[derive(Debug, Clone)]
pub struct TurnConfig {
    pub url: String,
    pub username: String,
    pub credential: String,
    /// Optional coturn `static-auth-secret` (`use-auth-secret`). When set, generates ephemeral
    /// short-lived HMAC-SHA1 credentials so the permanent secret NEVER leaves the host PC.
    pub rest_secret: Option<String>,
    pub force_relay: bool,
}

impl TurnConfig {
    pub fn is_valid(&self) -> bool {
        !self.url.trim().is_empty()
    }

    /// Resolves effective `(username, credential)` pair for either static auth or coturn REST secret.
    pub fn resolve_credentials(&self, ttl_secs: u64) -> (String, String) {
        if let Some(ref secret) = self.rest_secret {
            let trimmed = secret.trim();
            if !trimmed.is_empty() {
                return generate_ephemeral_turn_creds(trimmed, "sse", ttl_secs);
            }
        }
        (self.username.trim().to_string(), self.credential.trim().to_string())
    }
}

/// Generates coturn REST API ephemeral credentials (`<unix_expiry>:<label>`, Base64 HMAC-SHA1).
pub fn generate_ephemeral_turn_creds(secret: &str, label: &str, ttl_secs: u64) -> (String, String) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let expiry = now.saturating_add(ttl_secs.max(60));
    let username = format!("{expiry}:{label}");
    let mut mac = Hmac::<Sha1>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key len");
    mac.update(username.as_bytes());
    let credential = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    (username, credential)
}

/// Normalizes a TURN URL to UDP-only (`turn:host[:port]?transport=udp`).
/// Rejects `turns:` and `?transport=tcp` because ScreenShare Enhanced avoids TCP relay latency.
pub fn normalize_udp_turn_url(raw_url: &str) -> Option<String> {
    let s = raw_url.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("turns:") || lower.contains("transport=tcp") {
        return None;
    }
    let rest = if let Some(r) = s.strip_prefix("turn:").or_else(|| s.strip_prefix("TURN:")) {
        r
    } else {
        s
    };
    let (host_port, _query) = rest.split_once('?').unwrap_or((rest, ""));
    let hp = host_port.trim();
    if hp.is_empty() {
        return None;
    }
    Some(format!("turn:{hp}?transport=udp"))
}

/// Parses a UDP-only `turn:host[:port][?transport=udp]` URL into `SocketAddr`.
/// Rejects `turns:` and `?transport=tcp`.
pub fn parse_turn_server_addr(raw_url: &str) -> Option<SocketAddr> {
    let normalized = normalize_udp_turn_url(raw_url)?;
    let rest = normalized.strip_prefix("turn:")?;
    let host_port = rest.split('?').next().unwrap_or(rest).trim();
    let default_port = 3478u16;
    let candidate = if host_port.starts_with('[') {
        if host_port.contains("]:") {
            host_port.to_string()
        } else {
            format!("{host_port}:{default_port}")
        }
    } else if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:{default_port}")
    };
    let mut addrs = candidate.to_socket_addrs().ok()?;
    addrs.find(|a| a.is_ipv4()).or_else(|| candidate.to_socket_addrs().ok()?.next())
}

fn push_attr(buf: &mut Vec<u8>, attr_type: u16, value: &[u8]) {
    buf.extend_from_slice(&attr_type.to_be_bytes());
    buf.extend_from_slice(&(value.len() as u16).to_be_bytes());
    buf.extend_from_slice(value);
    let pad = (4 - (value.len() % 4)) % 4;
    for _ in 0..pad {
        buf.push(0);
    }
}

fn encode_xor_addr(addr: SocketAddr, tx_id: &[u8; 12]) -> Vec<u8> {
    let cookie = STUN_MAGIC.to_be_bytes();
    let port = addr.port() ^ 0x2112;
    match addr.ip() {
        IpAddr::V4(ip) => {
            let mut out = Vec::with_capacity(8);
            out.push(0);
            out.push(0x01);
            out.extend_from_slice(&port.to_be_bytes());
            let o = ip.octets();
            for i in 0..4 {
                out.push(o[i] ^ cookie[i]);
            }
            out
        }
        IpAddr::V6(ip) => {
            let mut out = Vec::with_capacity(20);
            out.push(0);
            out.push(0x02);
            out.extend_from_slice(&port.to_be_bytes());
            let o = ip.octets();
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&cookie);
            mask[4..16].copy_from_slice(tx_id);
            for i in 0..16 {
                out.push(o[i] ^ mask[i]);
            }
            out
        }
    }
}

fn decode_xor_addr(val: &[u8], tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 4 {
        return None;
    }
    let cookie = STUN_MAGIC.to_be_bytes();
    let port = u16::from_be_bytes([val[2], val[3]]) ^ 0x2112;
    match val[1] {
        0x01 if val.len() >= 8 => {
            let ip = Ipv4Addr::new(
                val[4] ^ cookie[0],
                val[5] ^ cookie[1],
                val[6] ^ cookie[2],
                val[7] ^ cookie[3],
            );
            Some(SocketAddr::new(IpAddr::V4(ip), port))
        }
        0x02 if val.len() >= 20 => {
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&cookie);
            mask[4..16].copy_from_slice(tx_id);
            let mut o = [0u8; 16];
            for i in 0..16 {
                o[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(o)), port))
        }
        _ => None,
    }
}

fn append_message_integrity(pkt: &mut Vec<u8>, key: &[u8; 16]) {
    let total_with_mi = (pkt.len() - 20) + 24; // 4-byte attr hdr + 20-byte HMAC-SHA1
    pkt[2..4].copy_from_slice(&(total_with_mi as u16).to_be_bytes());
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("HMAC accepts 16-byte key");
    mac.update(pkt);
    let sig = mac.finalize().into_bytes();
    push_attr(pkt, ATTR_MESSAGE_INTEGRITY, &sig);
}

fn build_stun_header(msg_type: u16, tx_id: &[u8; 12]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(128);
    buf.extend_from_slice(&msg_type.to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes()); // length patched later
    buf.extend_from_slice(&STUN_MAGIC.to_be_bytes());
    buf.extend_from_slice(tx_id);
    buf
}

fn finalize_length(pkt: &mut [u8]) {
    let body_len = (pkt.len() - 20) as u16;
    pkt[2..4].copy_from_slice(&body_len.to_be_bytes());
}

fn parse_attrs<'a>(pkt: &'a [u8]) -> Option<(u16, [u8; 12], Vec<(u16, &'a [u8])>)> {
    if pkt.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([pkt[0], pkt[1]]);
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let cookie = u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
    if cookie != STUN_MAGIC {
        return None;
    }
    let mut tx_id = [0u8; 12];
    tx_id.copy_from_slice(&pkt[8..20]);
    let end = (20 + msg_len).min(pkt.len());
    let mut attrs = Vec::new();
    let mut off = 20;
    while off + 4 <= end {
        let t = u16::from_be_bytes([pkt[off], pkt[off + 1]]);
        let l = u16::from_be_bytes([pkt[off + 2], pkt[off + 3]]) as usize;
        off += 4;
        if off + l > end {
            break;
        }
        attrs.push((t, &pkt[off..off + l]));
        off += (l + 3) & !3;
    }
    Some((msg_type, tx_id, attrs))
}

fn compute_long_term_key(user: &str, realm: &str, pass: &str) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(format!("{user}:{realm}:{pass}").as_bytes());
    let out = hasher.finalize();
    let mut key = [0u8; 16];
    key.copy_from_slice(&out);
    key
}

/// Active UDP TURN allocation backed by its own `UdpSocket`.
pub struct TurnAllocation {
    pub socket: UdpSocket,
    pub server_addr: SocketAddr,
    pub relayed_addr: SocketAddr,
    pub username: String,
    pub realm: String,
    pub nonce: String,
    pub key: [u8; 16],
    pub permissions: HashMap<IpAddr, Instant>,
    pub last_refresh: Instant,
}

impl TurnAllocation {
    pub async fn allocate(cfg: &TurnConfig) -> Result<Self, String> {
        let server_addr = parse_turn_server_addr(&cfg.url)
            .ok_or_else(|| format!("Invalid or non-UDP TURN URL (only UDP `turn:` is used, no TCP/TLS): {}", cfg.url))?;
        let (username, password) = cfg.resolve_credentials(3600);
        let bind_addr = if server_addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
        let socket = UdpSocket::bind(bind_addr).await.map_err(|e| format!("TURN UDP bind failed: {e}"))?;

        // Step 1: Unauthenticated Allocate request to obtain REALM + NONCE
        let tx1: [u8; 12] = rand::random();
        let mut req1 = build_stun_header(MSG_ALLOCATE_REQ, &tx1);
        push_attr(&mut req1, ATTR_REQUESTED_TRANSPORT, &[17u8, 0, 0, 0]); // UDP = 17
        finalize_length(&mut req1);
        socket.send_to(&req1, server_addr).await.map_err(|e| format!("TURN send failed: {e}"))?;

        let mut buf = [0u8; 1500];
        let (realm, nonce) = match tokio::time::timeout(Duration::from_millis(2000), socket.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                let Some((mtype, rtx, attrs)) = parse_attrs(&buf[..n]) else {
                    return Err("Malformed TURN allocate response".to_string());
                };
                if rtx != tx1 {
                    return Err("TURN tx_id mismatch".to_string());
                }
                if mtype == MSG_ALLOCATE_RESP {
                    let relayed = attrs
                        .iter()
                        .find(|(t, _)| *t == ATTR_XOR_RELAYED_ADDRESS)
                        .and_then(|(_, v)| decode_xor_addr(v, &tx1))
                        .ok_or("TURN allocate succeeded without XOR-RELAYED-ADDRESS")?;
                    info!("[turn] Anonymous allocation ready: {relayed} via {server_addr}");
                    return Ok(Self {
                        socket,
                        server_addr,
                        relayed_addr: relayed,
                        username,
                        realm: String::new(),
                        nonce: String::new(),
                        key: [0u8; 16],
                        permissions: HashMap::new(),
                        last_refresh: Instant::now(),
                    });
                }
                if mtype != MSG_ALLOCATE_ERR {
                    return Err(format!("Unexpected TURN response type 0x{mtype:04x}"));
                }
                let realm = attrs
                    .iter()
                    .find(|(t, _)| *t == ATTR_REALM)
                    .map(|(_, v)| String::from_utf8_lossy(v).to_string())
                    .unwrap_or_default();
                let nonce = attrs
                    .iter()
                    .find(|(t, _)| *t == ATTR_NONCE)
                    .map(|(_, v)| String::from_utf8_lossy(v).to_string())
                    .unwrap_or_default();
                if realm.is_empty() || nonce.is_empty() {
                    let err_txt = attrs
                        .iter()
                        .find(|(t, _)| *t == ATTR_ERROR_CODE)
                        .map(|(_, v)| {
                            if v.len() >= 4 {
                                format!("{} {}", (v[2] as u16) * 100 + v[3] as u16, String::from_utf8_lossy(&v[4..]))
                            } else {
                                "unknown".to_string()
                            }
                        })
                        .unwrap_or_else(|| "no realm/nonce".to_string());
                    return Err(format!("TURN allocate challenge failed: {err_txt}"));
                }
                (realm, nonce)
            }
            _ => return Err(format!("TURN server {server_addr} timed out")),
        };

        // Step 2: Authenticated Allocate request
        let key = compute_long_term_key(&username, &realm, &password);
        let tx2: [u8; 12] = rand::random();
        let mut req2 = build_stun_header(MSG_ALLOCATE_REQ, &tx2);
        push_attr(&mut req2, ATTR_REQUESTED_TRANSPORT, &[17u8, 0, 0, 0]);
        push_attr(&mut req2, ATTR_LIFETIME, &600u32.to_be_bytes());
        push_attr(&mut req2, ATTR_USERNAME, username.as_bytes());
        push_attr(&mut req2, ATTR_REALM, realm.as_bytes());
        push_attr(&mut req2, ATTR_NONCE, nonce.as_bytes());
        append_message_integrity(&mut req2, &key);

        socket.send_to(&req2, server_addr).await.map_err(|e| format!("TURN auth send failed: {e}"))?;

        let relayed_addr = match tokio::time::timeout(Duration::from_millis(2500), socket.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                let Some((mtype, rtx, attrs)) = parse_attrs(&buf[..n]) else {
                    return Err("Malformed TURN auth response".to_string());
                };
                if rtx != tx2 {
                    return Err("TURN auth tx_id mismatch".to_string());
                }
                if mtype != MSG_ALLOCATE_RESP {
                    let err_txt = attrs
                        .iter()
                        .find(|(t, _)| *t == ATTR_ERROR_CODE)
                        .map(|(_, v)| {
                            if v.len() >= 4 {
                                format!("{} {}", (v[2] as u16) * 100 + v[3] as u16, String::from_utf8_lossy(&v[4..]))
                            } else {
                                "unknown".to_string()
                            }
                        })
                        .unwrap_or_else(|| format!("0x{mtype:04x}"));
                    return Err(format!("TURN auth rejected: {err_txt}"));
                }
                attrs
                    .iter()
                    .find(|(t, _)| *t == ATTR_XOR_RELAYED_ADDRESS)
                    .and_then(|(_, v)| decode_xor_addr(v, &tx2))
                    .ok_or("TURN auth response missing XOR-RELAYED-ADDRESS")?
            }
            _ => return Err("TURN authenticated allocate timed out".to_string()),
        };

        info!("[turn] UDP relay allocated: {relayed_addr} via {server_addr}");
        Ok(Self {
            socket,
            server_addr,
            relayed_addr,
            username,
            realm,
            nonce,
            key,
            permissions: HashMap::new(),
            last_refresh: Instant::now(),
        })
    }

    pub async fn maybe_refresh(&mut self) {
        if self.last_refresh.elapsed() < Duration::from_secs(240) {
            return;
        }
        self.last_refresh = Instant::now();
        let tx: [u8; 12] = rand::random();
        let mut req = build_stun_header(MSG_REFRESH_REQ, &tx);
        push_attr(&mut req, ATTR_LIFETIME, &600u32.to_be_bytes());
        if !self.realm.is_empty() {
            push_attr(&mut req, ATTR_USERNAME, self.username.as_bytes());
            push_attr(&mut req, ATTR_REALM, self.realm.as_bytes());
            push_attr(&mut req, ATTR_NONCE, self.nonce.as_bytes());
            append_message_integrity(&mut req, &self.key);
        } else {
            finalize_length(&mut req);
        }
        if let Err(e) = self.socket.send_to(&req, self.server_addr).await {
            warn!("[turn] Refresh failed: {e}");
        } else {
            debug!("[turn] Sent allocation refresh");
        }
    }

    pub async fn ensure_permission(&mut self, peer_ip: IpAddr) {
        if let Some(ts) = self.permissions.get(&peer_ip) {
            if ts.elapsed() < Duration::from_secs(180) {
                return;
            }
        }
        self.permissions.insert(peer_ip, Instant::now());
        let tx: [u8; 12] = rand::random();
        let mut req = build_stun_header(MSG_CREATE_PERM_REQ, &tx);
        let xor_peer = encode_xor_addr(SocketAddr::new(peer_ip, 0), &tx);
        push_attr(&mut req, ATTR_XOR_PEER_ADDRESS, &xor_peer);
        if !self.realm.is_empty() {
            push_attr(&mut req, ATTR_USERNAME, self.username.as_bytes());
            push_attr(&mut req, ATTR_REALM, self.realm.as_bytes());
            push_attr(&mut req, ATTR_NONCE, self.nonce.as_bytes());
            append_message_integrity(&mut req, &self.key);
        } else {
            finalize_length(&mut req);
        }
        let _ = self.socket.send_to(&req, self.server_addr).await;
    }

    pub async fn send_relayed(&mut self, dest: SocketAddr, data: &[u8]) {
        self.ensure_permission(dest.ip()).await;
        let tx: [u8; 12] = rand::random();
        let mut ind = build_stun_header(MSG_SEND_IND, &tx);
        let xor_peer = encode_xor_addr(dest, &tx);
        push_attr(&mut ind, ATTR_XOR_PEER_ADDRESS, &xor_peer);
        push_attr(&mut ind, ATTR_DATA, data);
        finalize_length(&mut ind);
        let _ = self.socket.send_to(&ind, self.server_addr).await;
    }

    /// Parses an incoming packet on the TURN socket. Returns `Some((peer_src, payload_slice))`
    /// if it is a TURN Data Indication carrying peer media/ICE packets.
    pub fn parse_data_indication<'a>(pkt: &'a [u8]) -> Option<(SocketAddr, &'a [u8])> {
        let (mtype, tx_id, attrs) = parse_attrs(pkt)?;
        if mtype != MSG_DATA_IND {
            return None;
        }
        let peer_addr = attrs
            .iter()
            .find(|(t, _)| *t == ATTR_XOR_PEER_ADDRESS)
            .and_then(|(_, v)| decode_xor_addr(v, &tx_id))?;
        let data = attrs
            .iter()
            .find(|(t, _)| *t == ATTR_DATA)
            .map(|(_, v)| *v)?;
        Some((peer_addr, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ephemeral_turn_creds_follow_coturn_rest_format() {
        let (user, pass) = generate_ephemeral_turn_creds("super-secret", "sse", 600);
        let parts: Vec<&str> = user.split(':').collect();
        assert_eq!(parts.len(), 2);
        assert!(parts[0].parse::<u64>().unwrap() > 1_700_000_000);
        assert_eq!(parts[1], "sse");
        assert!(!pass.is_empty());
        assert!(base64::engine::general_purpose::STANDARD.decode(&pass).is_ok());
    }

    #[test]
    fn xor_addr_roundtrip_v4_and_v6() {
        let tx = [7u8; 12];
        let v4: SocketAddr = "203.0.113.42:49152".parse().unwrap();
        assert_eq!(decode_xor_addr(&encode_xor_addr(v4, &tx), &tx), Some(v4));
        let v6: SocketAddr = "[2001:db8::1]:3478".parse().unwrap();
        assert_eq!(decode_xor_addr(&encode_xor_addr(v6, &tx), &tx), Some(v6));
    }

    #[test]
    fn parses_udp_turn_urls_and_rejects_tcp_or_tls() {
        let a = parse_turn_server_addr("turn:127.0.0.1").unwrap();
        assert_eq!(a.port(), 3478);
        assert_eq!(
            normalize_udp_turn_url("turn:127.0.0.1:3478").as_deref(),
            Some("turn:127.0.0.1:3478?transport=udp")
        );
        assert!(parse_turn_server_addr("turns:127.0.0.1:5350").is_none());
        assert!(parse_turn_server_addr("turn:127.0.0.1:3478?transport=tcp").is_none());
        assert!(normalize_udp_turn_url("turns:turn.example.com:5349").is_none());
        assert!(normalize_udp_turn_url("turn:turn.example.com:3478?transport=tcp").is_none());
    }
}
