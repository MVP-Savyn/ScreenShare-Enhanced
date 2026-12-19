//! Linux backend with Wayland / Hyprland / X11 source & refresh-rate detection.
//! Uses `hyprctl` on Hyprland for accurate monitor Hz and real client windows,
//! while Electron's PipeWire / xdg-desktop-portal WebRTC capture handles media streams.

use super::AudioChunk;
use crate::types::{AudioStatus, AudioTarget, CaptureSource, SourceKind, SystemCapabilities};
use serde_json::Value;
use std::process::Command;
use tokio::sync::broadcast;

fn is_wayland() -> bool {
    std::env::var("WAYLAND_DISPLAY").map(|s| !s.is_empty()).unwrap_or(false)
        || std::env::var("XDG_SESSION_TYPE")
            .map(|s| s.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false)
}

fn is_hyprland() -> bool {
    std::env::var("HYPRLAND_INSTANCE_SIGNATURE")
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

fn has_command(cmd: &str) -> bool {
    Command::new("which")
        .arg(cmd)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn hyprctl_json(subcmd: &str) -> Option<Value> {
    let out = Command::new("hyprctl").args([subcmd, "-j"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn list_hyprland_sources() -> Vec<CaptureSource> {
    let mut sources = Vec::new();
    if let Some(Value::Array(mons)) = hyprctl_json("monitors") {
        for (idx, m) in mons.into_iter().enumerate() {
            let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("Monitor").to_string();
            let width = m.get("width").and_then(|v| v.as_i64()).unwrap_or(1920) as i32;
            let height = m.get("height").and_then(|v| v.as_i64()).unwrap_or(1080) as i32;
            let x = m.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y = m.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let refresh_hz = m
                .get("refreshRate")
                .and_then(|v| v.as_f64())
                .map(|r| r.round().max(1.0) as u32)
                .unwrap_or(60);
            let focused = m.get("focused").and_then(|v| v.as_bool()).unwrap_or(idx == 0);
            sources.push(CaptureSource {
                id: format!("screen:{idx}:{name}"),
                kind: SourceKind::Screen,
                title: format!("Pantalla {name}"),
                pid: 0,
                width,
                height,
                x,
                y,
                is_primary: focused || idx == 0,
                hwnd: 0,
                process_name: Some("hyprland".to_string()),
                refresh_hz,
            });
        }
    }

    if let Some(Value::Array(clients)) = hyprctl_json("clients") {
        for c in clients {
            let mapped = c.get("mapped").and_then(|v| v.as_bool()).unwrap_or(true);
            let hidden = c.get("hidden").and_then(|v| v.as_bool()).unwrap_or(false);
            if !mapped || hidden {
                continue;
            }
            let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
            if title.is_empty() {
                continue;
            }
            let class = c.get("class").and_then(|v| v.as_str()).unwrap_or("").trim();
            let pid = c.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let addr = c.get("address").and_then(|v| v.as_str()).unwrap_or("");
            let size = c.get("size").and_then(|v| v.as_array());
            let at = c.get("at").and_then(|v| v.as_array());
            let w = size.and_then(|a| a.first()).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let h = size.and_then(|a| a.get(1)).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let x = at.and_then(|a| a.first()).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y = at.and_then(|a| a.get(1)).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            if w < 80 || h < 80 {
                continue;
            }
            sources.push(CaptureSource {
                id: format!("window:hypr:{addr}"),
                kind: SourceKind::Window,
                title: title.to_string(),
                pid,
                width: w,
                height: h,
                x,
                y,
                is_primary: false,
                hwnd: 0,
                process_name: if class.is_empty() { None } else { Some(class.to_string()) },
                refresh_hz: 0,
            });
        }
    }
    sources
}

pub fn list_sources() -> Result<Vec<CaptureSource>, String> {
    if is_hyprland() {
        let srcs = list_hyprland_sources();
        if !srcs.is_empty() {
            return Ok(srcs);
        }
    }
    Ok(Vec::new())
}

pub fn capabilities(
    cloudflared_installed: bool,
    cloudflared_path: Option<String>,
    lan_ip: Option<String>,
) -> SystemCapabilities {
    let wayland = is_wayland();
    let hyprland = is_hyprland();
    let pipewire = has_command("pw-record") || has_command("wpctl");
    let displays = if hyprland {
        list_hyprland_sources()
            .into_iter()
            .filter(|s| s.kind == SourceKind::Screen)
            .count()
    } else {
        0
    };

    let mut capture_chain = Vec::new();
    if hyprland {
        capture_chain.push("Wayland Hyprland + xdg-desktop-portal-hyprland (PipeWire)".to_string());
    } else if wayland {
        capture_chain.push("Wayland + xdg-desktop-portal (PipeWire)".to_string());
    }
    capture_chain.push("Electron desktopCapturer HW (PipeWire / X11)".to_string());
    if !wayland {
        capture_chain.push("X11 XShm fallback".to_string());
    }

    SystemCapabilities {
        os: "linux".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_build: if hyprland { 2 } else if wayland { 1 } else { 0 },
        process_loopback_supported: pipewire,
        cpu_cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        displays,
        cloudflared_installed,
        cloudflared_path,
        capture_chain,
        encoder_chain: vec![
            "VA-API / NVENC HW (Chromium / Electron)".to_string(),
            "Software H.264 / VP9 (OpenH264 / libvpx)".to_string(),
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
        Err("En Linux (Wayland/Hyprland), el audio se gestiona vía PipeWire / navegador.".to_string())
    }
    pub fn stop(&self) {}
    pub fn status(&self) -> AudioStatus {
        AudioStatus {
            running: false,
            backend: if has_command("pw-record") {
                "pipewire".to_string()
            } else {
                "electron-audio".to_string()
            },
            mode: "idle".to_string(),
            target_pid: 0,
            sample_rate: 48_000,
            channels: 2,
            process_loopback_supported: has_command("pw-record"),
            last_error: None,
        }
    }
    pub fn subscribe(&self) -> broadcast::Receiver<AudioChunk> {
        self.tx.subscribe()
    }
}
