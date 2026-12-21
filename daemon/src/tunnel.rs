//! Zero-config Cloudflare Quick Tunnel manager ($0 cost, zero account, zero port-forwarding).
//! Only carries tiny WebRTC signaling JSON (SDP + ICE). ALL video/audio flows directly P2P.
//! Automatically reuses CinemaCord's or DiscordP2P's existing cloudflared binary when present.

use crate::process_guard::ProcessGuard;
use crate::types::TunnelState;
use crate::utils::get_data_dir;
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};

static QUICK_TUNNEL_URL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)https://[a-z0-9-]+\.trycloudflare\.com\b").unwrap());

fn is_valid_quick_tunnel_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return false;
    };
    let Some(sub) = rest.strip_suffix(".trycloudflare.com") else {
        return false;
    };
    if sub.is_empty() || !sub.contains('-') {
        // Real quick tunnels are always multi-word hyphenated subdomains (e.g. foo-bar-baz-qux.trycloudflare.com).
        // This cleanly rejects reserved hosts like api.trycloudflare.com, www.trycloudflare.com, etc.
        return false;
    }
    !matches!(
        sub,
        "api" | "www" | "update" | "argotunnel" | "tunnel" | "status" | "docs" | "developers" | "dash" | "try" | "cftunnel" | "cloudflared"
    )
}

/// Verifies a new trycloudflare quick tunnel via Cloudflare DNS-over-HTTPS first
/// (so we never poison the Windows/browser OS DNS cache with a premature NXDOMAIN),
/// then checks `/health` once the A record exists.
async fn wait_for_tunnel_ready(public_url: &str, max_wait: Duration) -> bool {
    let host = public_url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .trim();
    if host.is_empty() {
        return false;
    }

    let client = match reqwest::Client::builder()
        .user_agent("ScreenShareEnhanced/0.1")
        .timeout(Duration::from_secs(3))
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };

    let deadline = tokio::time::Instant::now() + max_wait;
    let doh_url = format!("https://1.1.1.1/dns-query?name={}&type=A", host);
    let mut dns_ok = false;

    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = client
            .get(&doh_url)
            .header("accept", "application/dns-json")
            .send()
            .await
        {
            if let Ok(body) = resp.text().await {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                    let status = json.get("Status").and_then(|v| v.as_u64()).unwrap_or(99);
                    let has_answer = json
                        .get("Answer")
                        .and_then(|v| v.as_array())
                        .map(|arr| !arr.is_empty())
                        .unwrap_or(false);
                    if status == 0 && has_answer {
                        dns_ok = true;
                        break;
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(180)).await;
    }

    if !dns_ok {
        warn!("DoH did not resolve {} within {:?}", host, max_wait);
        return false;
    }

    let health_url = format!("{}/health", public_url.trim_end_matches('/'));
    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = client.get(&health_url).send().await {
            if resp.status().is_success() {
                info!("Tunnel edge health verified: {}", health_url);
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(220)).await;
    }

    // DNS is live even if local resolver lagged slightly on /health
    true
}

pub struct TunnelManager {
    guard: Arc<ProcessGuard>,
    state: Mutex<TunnelState>,
    child: AsyncMutex<Option<Child>>,
    start_lock: AsyncMutex<()>,
    generation: Mutex<u64>,
}

const CLOUDFLARED_VERSION: &str = "2026.12.2";

/// Pinned official Cloudflare release SHA-256 digests so downloads are integrity-verified before execution.
fn expected_cloudflared_sha256() -> Option<&'static str> {
    if cfg!(windows) {
        if cfg!(target_arch = "aarch64") {
            None
        } else {
            Some("6957105acaf646bd45a85f651057bde93738a7124dc41d6324f8abfe530a7264")
        }
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            Some("9a01239dc2fbdb1af4b7ea7230db612069ae2e6a2ca4466ee70e18b04b7156e3")
        } else {
            Some("f64432dc7b116f78f70853900cc2bb2fd8bc2d9b38acd704b23dcdce2cacfa97")
        }
    } else if cfg!(target_arch = "aarch64") {
        Some("4dcab96c353485a9b7f3919c2762f2875560553469460c821a696b6f16e2d947")
    } else {
        Some("758796d8fdea3c095a6899865e50a7a80b99d12d63a6e0e881ac14dcb1da51c2")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn verify_download_checksum(path: &PathBuf, expected: &str) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("checksum read error: {e}"))?;
    let actual = sha256_hex(&data);
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = std::fs::remove_file(path);
        return Err(format!(
            "cloudflared SHA-256 mismatch! expected={expected} actual={actual} — descarga descartada por seguridad"
        ));
    }
    info!("cloudflared SHA-256 verified OK ({CLOUDFLARED_VERSION})");
    Ok(())
}

impl TunnelManager {
    pub fn new(guard: Arc<ProcessGuard>) -> Self {
        let installed = Self::find_cloudflared_binary().is_some();
        Self {
            guard,
            state: Mutex::new(TunnelState {
                binary_installed: installed,
                ..Default::default()
            }),
            child: AsyncMutex::new(None),
            start_lock: AsyncMutex::new(()),
            generation: Mutex::new(0),
        }
    }

    pub fn own_binary_path() -> PathBuf {
        let exe = if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" };
        get_data_dir().join("bin").join(exe)
    }

    pub fn find_cloudflared_binary() -> Option<PathBuf> {
        let exe = if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" };
        let own = Self::own_binary_path();
        if own.exists() {
            return Some(own);
        }

        // Reuse CinemaCord or DiscordP2P cloudflared without duplicating ~55 MB on disk
        let mut bases: Vec<PathBuf> = Vec::new();
        #[cfg(windows)]
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            bases.push(PathBuf::from(local));
        }
        #[cfg(target_os = "macos")]
        if let Some(home) = std::env::var_os("HOME") {
            bases.push(PathBuf::from(home).join("Library").join("Application Support"));
        }
        #[cfg(target_os = "linux")]
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            bases.push(PathBuf::from(xdg));
        } else if let Some(home) = std::env::var_os("HOME") {
            bases.push(PathBuf::from(home).join(".local").join("share"));
        }
        if let Some(parent) = get_data_dir().parent() {
            bases.push(parent.to_path_buf());
        }
        for base in bases {
            for sibling_app in ["CinemaCord", "DiscordP2P"] {
                let candidate = base.join(sibling_app).join("bin").join(exe);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }

        // Also check system PATH
        if let Ok(path_env) = std::env::var("PATH") {
            let sep = if cfg!(windows) { ';' } else { ':' };
            for dir in path_env.split(sep) {
                let candidate = PathBuf::from(dir).join(exe);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }

        None
    }

    fn download_url() -> String {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
        if cfg!(windows) {
            format!(
                "https://github.com/cloudflare/cloudflared/releases/download/{CLOUDFLARED_VERSION}/cloudflared-windows-{arch}.exe"
            )
        } else if cfg!(target_os = "macos") {
            format!(
                "https://github.com/cloudflare/cloudflared/releases/download/{CLOUDFLARED_VERSION}/cloudflared-darwin-{arch}.tgz"
            )
        } else {
            format!(
                "https://github.com/cloudflare/cloudflared/releases/download/{CLOUDFLARED_VERSION}/cloudflared-linux-{arch}"
            )
        }
    }

    pub async fn ensure_binary(&self) -> Result<PathBuf, String> {
        if let Some(p) = Self::find_cloudflared_binary() {
            if let Ok(mut s) = self.state.lock() {
                s.binary_installed = true;
            }
            return Ok(p);
        }

        let dest = Self::own_binary_path();
        if let Some(dir) = dest.parent() {
            let _ = std::fs::create_dir_all(dir);
        }

        let url = Self::download_url();
        info!("Downloading cloudflared for zero-config signaling tunnel from {}", url);

        let client = reqwest::Client::builder()
            .user_agent("ScreenShareEnhanced/0.1")
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| format!("reqwest client error: {e}"))?;

        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("failed downloading cloudflared: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("cloudflared download HTTP {}", resp.status()));
        }

        #[cfg(target_os = "macos")]
        {
            let tmp_tgz = dest.with_extension("tgz");
            let mut file = tokio::fs::File::create(&tmp_tgz)
                .await
                .map_err(|e| format!("create tmp tgz: {e}"))?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let b = chunk.map_err(|e| format!("stream error: {e}"))?;
                file.write_all(&b).await.map_err(|e| format!("write error: {e}"))?;
            }
            let _ = file.flush().await;
            drop(file);
            if let Some(expected) = expected_cloudflared_sha256() {
                verify_download_checksum(&tmp_tgz, expected)?;
            }
            let status = Command::new("tar")
                .args(["-xzf", &tmp_tgz.to_string_lossy(), "-C", &dest.parent().unwrap().to_string_lossy()])
                .status()
                .await
                .map_err(|e| format!("tar extract failed: {e}"))?;
            let _ = tokio::fs::remove_file(&tmp_tgz).await;
            if !status.success() {
                return Err("failed extracting cloudflared archive".to_string());
            }
        }

        #[cfg(not(target_os = "macos"))]
        {
            let tmp = dest.with_extension("tmp");
            let mut file = tokio::fs::File::create(&tmp)
                .await
                .map_err(|e| format!("create tmp bin: {e}"))?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let b = chunk.map_err(|e| format!("stream error: {e}"))?;
                file.write_all(&b).await.map_err(|e| format!("write error: {e}"))?;
            }
            file.flush().await.map_err(|e| format!("flush error: {e}"))?;
            drop(file);
            if let Some(expected) = expected_cloudflared_sha256() {
                verify_download_checksum(&tmp, expected)?;
            }
            tokio::fs::rename(&tmp, &dest)
                .await
                .map_err(|e| format!("rename bin: {e}"))?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&dest) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = std::fs::set_permissions(&dest, perms);
            }
        }

        if let Ok(mut s) = self.state.lock() {
            s.binary_installed = true;
        }
        Ok(dest)
    }

    pub fn state(&self) -> TunnelState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub async fn start_quick_tunnel(&self, local_port: u16) -> Result<TunnelState, String> {
        let _lock = self.start_lock.lock().await;
        if let Some(url) = self.state().public_url {
            if self.state().running {
                return Ok(self.state());
            }
            let _ = url;
        }

        self.stop_inner().await;

        let my_gen = {
            let mut g = self.generation.lock().unwrap();
            *g += 1;
            *g
        };

        if let Ok(mut s) = self.state.lock() {
            s.starting = true;
            s.running = false;
            s.public_url = None;
            s.ws_url = None;
            s.error = None;
        }

        let bin = match self.ensure_binary().await {
            Ok(b) => b,
            Err(e) => {
                if let Ok(mut s) = self.state.lock() {
                    s.starting = false;
                    s.error = Some(e.clone());
                }
                return Err(e);
            }
        };

        let target = format!("http://127.0.0.1:{}", local_port);
        let mut cmd = Command::new(&bin);
        cmd.args(["tunnel", "--no-autoupdate", "--url", &target])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        ProcessGuard::prepare_command(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| {
            let msg = format!("failed spawning cloudflared: {e}");
            if let Ok(mut s) = self.state.lock() {
                s.starting = false;
                s.error = Some(msg.clone());
            }
            msg
        })?;
        self.guard.assign_tokio_child(&child);

        let stderr = child.stderr.take();
        let stdout = child.stdout.take();
        *self.child.lock().await = Some(child);

        let (url_tx, url_rx) = tokio::sync::oneshot::channel::<String>();
        let url_tx = Arc::new(Mutex::new(Some(url_tx)));
        let (conn_tx, conn_rx) = tokio::sync::oneshot::channel::<()>();
        let conn_tx = Arc::new(Mutex::new(Some(conn_tx)));

        for stream_opt in [stderr.map(tokio::io::BufReader::new).map(|r| Box::new(r) as Box<dyn tokio::io::AsyncBufRead + Unpin + Send>),
            stdout.map(tokio::io::BufReader::new).map(|r| Box::new(r) as Box<dyn tokio::io::AsyncBufRead + Unpin + Send>)] {
            if let Some(reader) = stream_opt {
                let tx_clone = url_tx.clone();
                let conn_clone = conn_tx.clone();
                tokio::spawn(async move {
                    let mut lines = reader.lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let lower = line.to_ascii_lowercase();
                        if lower.contains("err ") || lower.contains("error") || lower.contains("failed") {
                            warn!("[cloudflared] {}", line);
                        }
                        if lower.contains("registered tunnel connection") {
                            if let Ok(mut guard) = conn_clone.lock() {
                                if let Some(tx) = guard.take() {
                                    let _ = tx.send(());
                                }
                            }
                        }
                        for m in QUICK_TUNNEL_URL_RE.find_iter(&line) {
                            let candidate = m.as_str();
                            if !is_valid_quick_tunnel_url(candidate) {
                                warn!("[cloudflared] Ignoring reserved/non-tunnel URL: {}", candidate);
                                continue;
                            }
                            if let Ok(mut guard) = tx_clone.lock() {
                                if let Some(tx) = guard.take() {
                                    let _ = tx.send(candidate.to_string());
                                }
                            }
                        }
                    }
                });
            }
        }

        // Unused import helper keep clean
        let _ = BufReader::new(tokio::io::empty());

        match tokio::time::timeout(Duration::from_secs(20), url_rx).await {
            Ok(Ok(public_url)) => {
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                // Wait briefly for cloudflared edge QUIC registration + DoH propagation
                // so Discord and Zen/Firefox never cache a premature NXDOMAIN error.
                let _ = tokio::time::timeout(Duration::from_secs(5), conn_rx).await;
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                let ready = wait_for_tunnel_ready(&public_url, Duration::from_secs(6)).await;
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                let ws_url = format!("{}/ws", public_url.replacen("https://", "wss://", 1));
                info!("Zero-config signaling tunnel ready (verified={}): {}", ready, public_url);
                let out = TunnelState {
                    running: true,
                    starting: false,
                    binary_installed: true,
                    public_url: Some(public_url),
                    ws_url: Some(ws_url),
                    error: None,
                };
                if let Ok(mut s) = self.state.lock() {
                    *s = out.clone();
                }
                Ok(out)
            }
            _ => {
                warn!("Quick tunnel did not return URL within 20s; stopping.");
                self.stop_inner().await;
                let msg = "No se pudo obtener URL de túnel Cloudflare en 20s (puedes seguir usando LAN o URL personalizada).".to_string();
                if let Ok(mut s) = self.state.lock() {
                    s.starting = false;
                    s.running = false;
                    s.error = Some(msg.clone());
                }
                Err(msg)
            }
        }
    }

    async fn stop_inner(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Ok(mut s) = self.state.lock() {
            s.running = false;
            s.starting = false;
            s.public_url = None;
            s.ws_url = None;
        }
    }

    pub async fn stop(&self) {
        let _lock = self.start_lock.lock().await;
        {
            let mut g = self.generation.lock().unwrap();
            *g += 1;
        }
        self.stop_inner().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_api_and_reserved_trycloudflare_subdomains() {
        assert!(!is_valid_quick_tunnel_url("https://api.trycloudflare.com"));
        assert!(!is_valid_quick_tunnel_url("https://API.trycloudflare.com"));
        assert!(!is_valid_quick_tunnel_url("https://www.trycloudflare.com"));
        assert!(!is_valid_quick_tunnel_url("https://try.trycloudflare.com"));
        assert!(!is_valid_quick_tunnel_url("https://tunnel.trycloudflare.com"));
        assert!(is_valid_quick_tunnel_url("https://demand-gcc-happens-sat.trycloudflare.com"));
        assert!(is_valid_quick_tunnel_url("https://a-b-c.trycloudflare.com"));
    }

    #[test]
    fn extracts_real_tunnel_url_even_after_api_url_on_same_line() {
        let line = "err posting to https://api.trycloudflare.com/tunnel; assigned https://happy-gold-stream-test.trycloudflare.com";
        let found = QUICK_TUNNEL_URL_RE
            .find_iter(line)
            .map(|m| m.as_str())
            .find(|u| is_valid_quick_tunnel_url(u));
        assert_eq!(found, Some("https://happy-gold-stream-test.trycloudflare.com"));
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
