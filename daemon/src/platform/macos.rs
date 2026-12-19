//! macOS backend with display refresh-rate probing via `system_profiler`.
//! Uses Electron's ScreenCaptureKit / VideoToolbox hardware capture path seamlessly
//! alongside the Rust signaling hub, Cloudflare Quick Tunnel, and P2P Swarm tree.

use super::AudioChunk;
use crate::types::{AudioStatus, AudioTarget, CaptureSource, SourceKind, SystemCapabilities};
use serde_json::Value;
use std::process::Command;
use tokio::sync::broadcast;

fn list_macos_displays() -> Vec<CaptureSource> {
    let mut out_sources = Vec::new();
    let Ok(out) = Command::new("system_profiler")
        .args(["SPDisplaysDataType", "-json"])
        .output()
    else {
        return out_sources;
    };
    if !out.status.success() {
        return out_sources;
    }
    let Ok(val) = serde_json::from_slice::<Value>(&out.stdout) else {
        return out_sources;
    };
    let Some(gpus) = val.get("SPDisplaysDataType").and_then(|v| v.as_array()) else {
        return out_sources;
    };
    let mut idx = 0usize;
    for gpu in gpus {
        let Some(ndrvs) = gpu.get("spdisplays_ndrvs").and_then(|v| v.as_array()) else {
            continue;
        };
        for d in ndrvs {
            let name = d
                .get("_name")
                .and_then(|v| v.as_str())
                .unwrap_or("Display")
                .to_string();
            let res_str = d
                .get("_spdisplays_resolution")
                .or_else(|| d.get("spdisplays_resolution"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let (mut w, mut h, mut hz) = (1920i32, 1080i32, 60u32);
            let tokens: Vec<&str> = res_str.split_whitespace().collect();
            for i in 0..tokens.len() {
                if tokens[i] == "x" && i >= 1 && i + 1 < tokens.len() {
                    if let (Ok(pw), Ok(ph)) = (tokens[i - 1].parse::<i32>(), tokens[i + 1].parse::<i32>()) {
                        w = pw;
                        h = ph;
                    }
                } else if tokens[i].eq_ignore_ascii_case("hz") && i >= 1 {
                    if let Ok(phz) = tokens[i - 1].parse::<f64>() {
                        hz = phz.round().max(1.0) as u32;
                    }
                }
            }
            let is_primary = d
                .get("spdisplays_main")
                .and_then(|v| v.as_str())
                .map(|s| s.eq_ignore_ascii_case("spdisplays_yes"))
                .unwrap_or(idx == 0);
            out_sources.push(CaptureSource {
                id: format!("screen:{idx}:{name}"),
                kind: SourceKind::Screen,
                title: name,
                pid: 0,
                width: w,
                height: h,
                x: 0,
                y: 0,
                is_primary,
                hwnd: 0,
                process_name: Some("windowserver".to_string()),
                refresh_hz: hz,
            });
            idx += 1;
        }
    }
    out_sources
}

pub fn list_sources() -> Result<Vec<CaptureSource>, String> {
    Ok(list_macos_displays())
}

pub fn capabilities(
    cloudflared_installed: bool,
    cloudflared_path: Option<String>,
    lan_ip: Option<String>,
) -> SystemCapabilities {
    let displays = list_macos_displays().len();
    SystemCapabilities {
        os: "macos".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_build: 0,
        process_loopback_supported: false,
        cpu_cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        displays,
        cloudflared_installed,
        cloudflared_path,
        capture_chain: vec![
            "Electron ScreenCaptureKit HW (activo)".to_string(),
            "CoreGraphics Display Stream fallback".to_string(),
        ],
        encoder_chain: vec![
            "VideoToolbox H.264 / HEVC HW (Chromium)".to_string(),
            "Software H.264 (OpenH264)".to_string(),
        ],
        lan_ip,
    }
}

pub struct StubAudioManager {
    tx: broadcast::Sender<AudioChunk>,
}

impl StubAudioManager {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(8);
        Self { tx }
    }
    pub fn start(&self, _target: AudioTarget) -> Result<AudioStatus, String> {
        Err("En macOS el audio se gestiona vía ScreenCaptureKit / Electron.".to_string())
    }
    pub fn stop(&self) {}
    pub fn status(&self) -> AudioStatus {
        AudioStatus {
            running: false,
            backend: "screencapturekit".to_string(),
            mode: "idle".to_string(),
            target_pid: 0,
            sample_rate: 48_000,
            channels: 2,
            process_loopback_supported: false,
            last_error: None,
        }
    }
    pub fn subscribe(&self) -> broadcast::Receiver<AudioChunk> {
        self.tx.subscribe()
    }
}
