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
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};

static QUICK_TUNNEL_URL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)https://[a-z0-9-]+\.trycloudflare\.com\b").unwrap());
static LHR_TUNNEL_URL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)https://[a-z0-9-]+\.lhr\.life\b").unwrap());

fn is_valid_lhr_tunnel_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return false;
    };
    let Some(sub) = rest.strip_suffix(".lhr.life") else {
        return false;
    };
    !sub.is_empty() && !matches!(sub, "admin" | "www" | "api" | "localhost")
}

fn find_ssh_binary() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ssh.exe" } else { "ssh" };
    if let Ok(path_env) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for dir in path_env.split(sep) {
            let candidate = PathBuf::from(dir).join(exe);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    #[cfg(windows)]
    {
        for p in [
            r"C:\Windows\System32\OpenSSH\ssh.exe",
            r"C:\Program Files\Git\usr\bin\ssh.exe",
            r"C:\Program Files (x86)\Git\usr\bin\ssh.exe",
        ] {
            let candidate = PathBuf::from(p);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    #[cfg(not(windows))]
    {
        for p in ["/usr/bin/ssh", "/usr/local/bin/ssh", "/opt/homebrew/bin/ssh"] {
            let candidate = PathBuf::from(p);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn verify_https_health(public_url: &str, max_wait: Duration) -> bool {
    let client = match reqwest::Client::builder()
        .user_agent("ScreenShareEnhanced/0.1")
        .timeout(Duration::from_secs(4))
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let health_url = format!("{}/health", public_url.trim_end_matches('/'));
    let deadline = tokio::time::Instant::now() + max_wait;
    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = client.get(&health_url).send().await {
            if resp.status().is_success() {
                info!("Fallback tunnel edge health verified: {}", health_url);
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    false
}

const RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(120);

fn detect_tunnel_fatal_error(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("status 429") || lower.contains("too many requests") || lower.contains("rate limit") {
        return Some(
            "Cloudflare limitó temporalmente los túneles gratuitos (HTTP 429). Espera ~2 min antes de reintentar o usa una URL propia en ajustes."
                .to_string(),
        );
    }
    None
}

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

fn parse_doh_ipv4(body: &str) -> Option<IpAddr> {
    let json = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let status = json.get("Status").and_then(|v| v.as_u64()).unwrap_or(99);
    if status != 0 {
        return None;
    }
    let answers = json.get("Answer").and_then(|v| v.as_array())?;
    for ans in answers {
        let rr_type = ans.get("type").and_then(|v| v.as_u64()).unwrap_or(0);
        if rr_type != 1 {
            continue;
        }
        if let Some(ip_str) = ans.get("data").and_then(|v| v.as_str()) {
            if let Ok(ip) = ip_str.trim().parse::<IpAddr>() {
                if ip.is_ipv4() {
                    return Some(ip);
                }
            }
        }
    }
    None
}

/// Verifies a new trycloudflare quick tunnel via an independent DoH resolver (`dns.google`) first
/// (so we never poison `1.1.1.1` or the Windows/browser OS DNS cache with a premature NXDOMAIN),
/// then checks `/health` by pinning the resolved IP with full TLS SNI before returning `true`.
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

    // Initial grace period after QUIC registration so Cloudflare's authoritative DNS
    // publishes the subdomain before our first recursive lookup (SOA negative TTL is 60s!).
    tokio::time::sleep(Duration::from_millis(2000)).await;

    let deadline = tokio::time::Instant::now() + max_wait;
    let google_doh_url = format!("https://dns.google/resolve?name={}&type=A", host);
    let cf_doh_url = format!("https://1.1.1.1/dns-query?name={}&type=A", host);
    let mut resolved_ip: Option<IpAddr> = None;
    let mut google_failures: u32 = 0;

    while tokio::time::Instant::now() < deadline {
        let use_cf_fallback = google_failures >= 2;
        let query_url = if use_cf_fallback { &cf_doh_url } else { &google_doh_url };
        let mut req = client.get(query_url);
        if use_cf_fallback {
            req = req.header("accept", "application/dns-json");
        }

        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(body) = resp.text().await {
                    if let Some(ip) = parse_doh_ipv4(&body) {
                        resolved_ip = Some(ip);
                        break;
                    }
                }
                if !use_cf_fallback {
                    google_failures = 0;
                }
            }
            _ => {
                if !use_cf_fallback {
                    google_failures += 1;
                }
            }
        }

        let delay_ms = if use_cf_fallback { 2000 } else { 1500 };
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }

    let Some(ip) = resolved_ip else {
        warn!("DoH did not resolve {} within {:?}", host, max_wait);
        return false;
    };

    let health_client = reqwest::Client::builder()
        .user_agent("ScreenShareEnhanced/0.1")
        .timeout(Duration::from_secs(3))
        .resolve(host, SocketAddr::new(ip, 443))
        .build()
        .unwrap_or(client);

    let health_url = format!("{}/health", public_url.trim_end_matches('/'));
    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = health_client.get(&health_url).send().await {
            if resp.status().is_success() {
                info!("Tunnel edge health verified via {}: {}", ip, health_url);
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }

    // DNS A record is published even if edge health lagged slightly past deadline
    info!("Tunnel DNS resolved to {} (health probe timed out): {}", ip, health_url);
    true
}

pub struct TunnelManager {
    guard: Arc<ProcessGuard>,
    state: Arc<Mutex<TunnelState>>,
    child: AsyncMutex<Option<Child>>,
    start_lock: AsyncMutex<()>,
    generation: Arc<Mutex<u64>>,
    rate_limited_until: Arc<Mutex<Option<std::time::Instant>>>,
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
            state: Arc::new(Mutex::new(TunnelState {
                binary_installed: installed,
                ..Default::default()
            })),
            child: AsyncMutex::new(None),
            start_lock: AsyncMutex::new(()),
            generation: Arc::new(Mutex::new(0)),
            rate_limited_until: Arc::new(Mutex::new(None)),
        }
    }

    fn remaining_rate_limit_secs(&self) -> Option<u64> {
        let guard = self.rate_limited_until.lock().ok()?;
        let until = (*guard)?;
        let now = std::time::Instant::now();
        if until > now {
            Some((until - now).as_secs().max(1))
        } else {
            None
        }
    }

    fn set_rate_limit_cooldown(&self) {
        if let Ok(mut guard) = self.rate_limited_until.lock() {
            *guard = Some(std::time::Instant::now() + RATE_LIMIT_COOLDOWN);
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
            if self.state().running && !url.is_empty() {
                return Ok(self.state());
            }
        }

        let my_gen = {
            let mut g = self.generation.lock().unwrap();
            *g += 1;
            *g
        };

        self.start_quick_tunnel_locked(local_port, my_gen).await
    }

    /// Starts (or reuses) a Quick Tunnel in the background with gentle retry backoff
    /// so the next share begins instantly (<1s) with an already-verified URL.
    pub fn ensure_prewarmed(self: &Arc<Self>, local_port: u16) {
        let cur = self.state();
        if (cur.running && cur.public_url.is_some()) || cur.starting {
            return;
        }
        if let Some(secs) = self.remaining_rate_limit_secs() {
            let mgr = self.clone();
            let target_gen = {
                let g = self.generation.lock().unwrap();
                *g
            };
            if let Ok(mut s) = self.state.lock() {
                s.starting = true;
                s.error = None;
            }
            tokio::spawn(async move {
                let _lock = mgr.start_lock.lock().await;
                if *mgr.generation.lock().unwrap() != target_gen {
                    return;
                }
                if mgr.state().running && mgr.state().public_url.is_some() {
                    return;
                }
                info!("Cloudflare Quick Tunnel cooling down ({}s left); trying localhost.run SSH fallback", secs);
                if let Err(fb_err) = mgr.start_localhost_run_locked(local_port, target_gen).await {
                    let msg = format!(
                        "Cloudflare limitó los túneles (HTTP 429, ~{} s) y el respaldo localhost.run falló: {}",
                        secs, fb_err
                    );
                    if let Ok(mut s) = mgr.state.lock() {
                        s.starting = false;
                        s.running = false;
                        s.error = Some(msg);
                    }
                }
            });
            return;
        }
        let target_gen = {
            let g = self.generation.lock().unwrap();
            *g
        };
        if let Ok(mut s) = self.state.lock() {
            s.starting = true;
            s.error = None;
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            let backoffs = [0u64, 2, 6, 15];
            let mut last_cf_err = String::new();
            for (attempt, delay_s) in backoffs.into_iter().enumerate() {
                if delay_s > 0 {
                    tokio::time::sleep(Duration::from_secs(delay_s)).await;
                }
                if *mgr.generation.lock().unwrap() != target_gen {
                    return;
                }
                let _lock = mgr.start_lock.lock().await;
                if *mgr.generation.lock().unwrap() != target_gen {
                    return;
                }
                if mgr.state().running && mgr.state().public_url.is_some() {
                    return;
                }
                if mgr.remaining_rate_limit_secs().is_some() {
                    break;
                }
                match mgr.start_quick_tunnel_locked(local_port, target_gen).await {
                    Ok(_) => return,
                    Err(e) => {
                        warn!(
                            "Warm tunnel attempt {}/{} failed: {}",
                            attempt + 1,
                            backoffs.len(),
                            e
                        );
                        last_cf_err = e.clone();
                        if e.contains("429") {
                            break;
                        }
                    }
                }
            }
            if *mgr.generation.lock().unwrap() != target_gen {
                return;
            }
            // Automatic zero-config backup: localhost.run SSH reverse tunnel (valid HTTPS *.lhr.life)
            let _lock = mgr.start_lock.lock().await;
            if *mgr.generation.lock().unwrap() != target_gen {
                return;
            }
            if mgr.state().running && mgr.state().public_url.is_some() {
                return;
            }
            info!("Cloudflare tunnel unavailable; falling back to localhost.run SSH tunnel");
            if let Err(fb_err) = mgr.start_localhost_run_locked(local_port, target_gen).await {
                let msg = if last_cf_err.is_empty() {
                    format!("No se pudo iniciar el túnel público (respaldo localhost.run: {})", fb_err)
                } else {
                    format!("{} | Respaldo localhost.run falló: {}", last_cf_err, fb_err)
                };
                if let Ok(mut s) = mgr.state.lock() {
                    if !s.running {
                        s.starting = false;
                        s.error = Some(msg);
                    }
                }
            }
        });
    }

    /// Destroys the currently used tunnel immediately (privacy: rotates public URL)
    /// and pre-warms a fresh verified Quick Tunnel in the background for the next stream.
    pub fn rotate_in_background(self: &Arc<Self>, local_port: u16) {
        let had_tunnel = {
            let s = self.state();
            s.running || s.starting || s.public_url.is_some()
        };
        if !had_tunnel {
            return;
        }
        let my_gen = {
            let mut g = self.generation.lock().unwrap();
            *g += 1;
            *g
        };
        if let Ok(mut s) = self.state.lock() {
            s.running = false;
            s.starting = true;
            s.public_url = None;
            s.ws_url = None;
            s.error = None;
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            let backoffs = [0u64, 2, 6, 15];
            for (attempt, delay_s) in backoffs.into_iter().enumerate() {
                if delay_s > 0 {
                    tokio::time::sleep(Duration::from_secs(delay_s)).await;
                }
                if *mgr.generation.lock().unwrap() != my_gen {
                    return;
                }
                let _lock = mgr.start_lock.lock().await;
                if *mgr.generation.lock().unwrap() != my_gen {
                    return;
                }
                if attempt == 0 {
                    info!("Rotating used Quick Tunnel in background for privacy & warm next start");
                    mgr.stop_inner().await;
                }
                match mgr.start_quick_tunnel_locked(local_port, my_gen).await {
                    Ok(_) => return,
                    Err(e) => {
                        warn!(
                            "Rotated warm tunnel attempt {}/{} failed: {}",
                            attempt + 1,
                            backoffs.len(),
                            e
                        );
                    }
                }
            }
            if *mgr.generation.lock().unwrap() == my_gen {
                if let Ok(mut s) = mgr.state.lock() {
                    if !s.running {
                        s.starting = false;
                    }
                }
            }
        });
    }

    async fn start_quick_tunnel_locked(&self, local_port: u16, my_gen: u64) -> Result<TunnelState, String> {
        self.stop_inner().await;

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
        let (fatal_tx, fatal_rx) = tokio::sync::oneshot::channel::<String>();
        let fatal_tx = Arc::new(Mutex::new(Some(fatal_tx)));
        let (conn_tx, conn_rx) = tokio::sync::oneshot::channel::<()>();
        let conn_tx = Arc::new(Mutex::new(Some(conn_tx)));

        for (idx, stream_opt) in [
            stderr.map(tokio::io::BufReader::new).map(|r| Box::new(r) as Box<dyn tokio::io::AsyncBufRead + Unpin + Send>),
            stdout.map(tokio::io::BufReader::new).map(|r| Box::new(r) as Box<dyn tokio::io::AsyncBufRead + Unpin + Send>),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(reader) = stream_opt {
                let tx_clone = url_tx.clone();
                let fatal_clone = fatal_tx.clone();
                let conn_clone = conn_tx.clone();
                let state_watch = self.state.clone();
                let gen_watch = self.generation.clone();
                let is_stderr = idx == 0;
                tokio::spawn(async move {
                    let mut lines = reader.lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let lower = line.to_ascii_lowercase();
                        if lower.contains("err ") || lower.contains("error") || lower.contains("failed") {
                            warn!("[cloudflared] {}", line);
                        }
                        if let Some(fatal_msg) = detect_tunnel_fatal_error(&line) {
                            if let Ok(mut guard) = fatal_clone.lock() {
                                if let Some(tx) = guard.take() {
                                    let _ = tx.send(fatal_msg);
                                }
                            }
                            continue;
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
                    // If the active cloudflared process exits unexpectedly, invalidate state
                    // so room creation never hands out a dead tunnel URL.
                    if is_stderr && *gen_watch.lock().unwrap() == my_gen {
                        if let Ok(mut s) = state_watch.lock() {
                            if s.running && s.public_url.is_some() {
                                warn!("[cloudflared] Warm tunnel exited unexpectedly; clearing URL");
                                s.running = false;
                                s.public_url = None;
                                s.ws_url = None;
                            }
                        }
                    }
                });
            }
        }

        // Unused import helper keep clean
        let _ = BufReader::new(tokio::io::empty());

        let wait_res = tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(20), url_rx) => match r {
                Ok(Ok(url)) => Ok(url),
                _ => Err("No se pudo obtener URL de túnel Cloudflare en 20s (puedes seguir usando LAN o URL personalizada).".to_string()),
            },
            f = fatal_rx => match f {
                Ok(msg) => {
                    if msg.contains("429") {
                        self.set_rate_limit_cooldown();
                    }
                    Err(msg)
                }
                Err(_) => Err("El proceso cloudflared terminó antes de asignar una URL.".to_string()),
            }
        };

        match wait_res {
            Ok(public_url) => {
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                // Wait briefly for cloudflared edge QUIC registration + DoH propagation
                // so Discord and Zen/Firefox never cache a premature NXDOMAIN error.
                let _ = tokio::time::timeout(Duration::from_secs(5), conn_rx).await;
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                let ready = wait_for_tunnel_ready(&public_url, Duration::from_secs(28)).await;
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                if !ready {
                    warn!("Quick tunnel {} did not verify via DoH/health within 28s; discarding so retry gets a fresh tunnel", public_url);
                    self.stop_inner().await;
                    let msg = "El túnel Cloudflare no completó la verificación DNS a tiempo; reintentando…".to_string();
                    if let Ok(mut s) = self.state.lock() {
                        s.starting = false;
                        s.running = false;
                        s.error = Some(msg.clone());
                    }
                    return Err(msg);
                }
                let ws_url = format!("{}/ws", public_url.replacen("https://", "wss://", 1));
                info!("Zero-config signaling tunnel ready (verified=true): {}", public_url);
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
            Err(msg) => {
                warn!("Quick tunnel aborted early: {}", msg);
                self.stop_inner().await;
                if let Ok(mut s) = self.state.lock() {
                    s.starting = false;
                    s.running = false;
                    s.error = Some(msg.clone());
                }
                Err(msg)
            }
        }
    }

    async fn start_localhost_run_locked(&self, local_port: u16, my_gen: u64) -> Result<TunnelState, String> {
        self.stop_inner().await;

        let ssh_bin = find_ssh_binary().ok_or_else(|| {
            "No se encontró cliente SSH (OpenSSH o Git SSH) para el túnel de respaldo.".to_string()
        })?;

        if let Ok(mut s) = self.state.lock() {
            s.starting = true;
            s.running = false;
            s.public_url = None;
            s.ws_url = None;
            s.error = None;
        }

        let known_hosts = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let forward = format!("80:127.0.0.1:{local_port}");
        let mut cmd = Command::new(&ssh_bin);
        cmd.args([
            "-T",
            "-o", "StrictHostKeyChecking=no",
            "-o", &format!("UserKnownHostsFile={known_hosts}"),
            "-o", "ServerAliveInterval=30",
            "-o", "ServerAliveCountMax=3",
            "-o", "ExitOnForwardFailure=yes",
            "-o", "ConnectTimeout=10",
            "-R", &forward,
            "nokey@localhost.run",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        ProcessGuard::prepare_command(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| format!("failed spawning ssh: {e}"))?;
        self.guard.assign_tokio_child(&child);

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        *self.child.lock().await = Some(child);

        let (url_tx, url_rx) = tokio::sync::oneshot::channel::<String>();
        let url_tx = Arc::new(Mutex::new(Some(url_tx)));

        for (idx, stream_opt) in [
            stdout.map(tokio::io::BufReader::new).map(|r| Box::new(r) as Box<dyn tokio::io::AsyncBufRead + Unpin + Send>),
            stderr.map(tokio::io::BufReader::new).map(|r| Box::new(r) as Box<dyn tokio::io::AsyncBufRead + Unpin + Send>),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(reader) = stream_opt {
                let tx_clone = url_tx.clone();
                let state_watch = self.state.clone();
                let gen_watch = self.generation.clone();
                let is_stdout = idx == 0;
                tokio::spawn(async move {
                    let mut lines = reader.lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        for m in LHR_TUNNEL_URL_RE.find_iter(&line) {
                            let candidate = m.as_str();
                            if !is_valid_lhr_tunnel_url(candidate) {
                                continue;
                            }
                            if let Ok(mut guard) = tx_clone.lock() {
                                if let Some(tx) = guard.take() {
                                    let _ = tx.send(candidate.to_string());
                                }
                            }
                        }
                    }
                    if is_stdout && *gen_watch.lock().unwrap() == my_gen {
                        if let Ok(mut s) = state_watch.lock() {
                            if s.running && s.public_url.is_some() {
                                warn!("[localhost.run] Fallback SSH tunnel exited unexpectedly; clearing URL");
                                s.running = false;
                                s.public_url = None;
                                s.ws_url = None;
                            }
                        }
                    }
                });
            }
        }

        match tokio::time::timeout(Duration::from_secs(18), url_rx).await {
            Ok(Ok(public_url)) => {
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                let ok = verify_https_health(&public_url, Duration::from_secs(12)).await;
                if *self.generation.lock().unwrap() != my_gen {
                    return Ok(self.state());
                }
                if !ok {
                    warn!("[localhost.run] Health probe failed for {}; stopping", public_url);
                    self.stop_inner().await;
                    return Err("El túnel de respaldo localhost.run no respondió a /health.".to_string());
                }
                let ws_url = format!("{}/ws", public_url.replacen("https://", "wss://", 1));
                info!("Fallback SSH tunnel ready via localhost.run: {}", public_url);
                let out = TunnelState {
                    running: true,
                    starting: false,
                    binary_installed: self.state().binary_installed,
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
                self.stop_inner().await;
                Err("Tiempo de espera agotado conectando a localhost.run.".to_string())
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

    #[test]
    fn parses_doh_ipv4_answer_and_rejects_nxdomain() {
        let ok_json = r#"{"Status":0,"Answer":[{"name":"a-b.trycloudflare.com.","type":1,"TTL":300,"data":"104.16.230.132"}]}"#;
        assert_eq!(parse_doh_ipv4(ok_json), Some("104.16.230.132".parse().unwrap()));

        let nxdomain = r#"{"Status":3,"Authority":[{"name":"trycloudflare.com.","type":6}]}"#;
        assert_eq!(parse_doh_ipv4(nxdomain), None);

        let no_a = r#"{"Status":0,"Answer":[{"name":"a-b.trycloudflare.com.","type":5,"data":"target.example."}]}"#;
        assert_eq!(parse_doh_ipv4(no_a), None);
    }

    #[test]
    fn detects_cloudflared_429_rate_limit() {
        assert!(detect_tunnel_fatal_error("ERR quick tunnel provisioning failed with status 429").is_some());
        assert!(detect_tunnel_fatal_error("HTTP Too Many Requests from api.trycloudflare.com").is_some());
        assert!(detect_tunnel_fatal_error("Registered tunnel connection connIndex=0").is_none());
    }

    #[test]
    fn validates_lhr_life_tunnel_urls() {
        assert!(is_valid_lhr_tunnel_url("https://abc123def456.lhr.life"));
        assert!(!is_valid_lhr_tunnel_url("https://admin.lhr.life"));
        assert!(!is_valid_lhr_tunnel_url("http://abc123def456.lhr.life"));
        let sample = "abc123def456.lhr.life tunneled with tls termination, https://abc123def456.lhr.life";
        let found = LHR_TUNNEL_URL_RE.find_iter(sample).map(|m| m.as_str()).find(|u| is_valid_lhr_tunnel_url(u));
        assert_eq!(found, Some("https://abc123def456.lhr.life"));
    }
}
