//! Linux backend stub — Phase 4 will implement xdg-desktop-portal + PipeWire + VA-API here.

use super::AudioChunk;
use crate::types::{AudioStatus, AudioTarget, CaptureSource, SystemCapabilities};
use tokio::sync::broadcast;

pub fn list_sources() -> Result<Vec<CaptureSource>, String> {
    Ok(Vec::new())
}

pub fn capabilities(
    cloudflared_installed: bool,
    cloudflared_path: Option<String>,
    lan_ip: Option<String>,
) -> SystemCapabilities {
    SystemCapabilities {
        os: "linux".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_build: 0,
        process_loopback_supported: false,
        cpu_cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        displays: 0,
        cloudflared_installed,
        cloudflared_path,
        capture_chain: vec![
            "xdg-desktop-portal + PipeWire (Fase 4)".to_string(),
            "Electron desktopCapturer HW (activo en v1)".to_string(),
            "X11 XShm fallback".to_string(),
        ],
        encoder_chain: vec![
            "VA-API / NVENC HW".to_string(),
            "Software H.264 (OpenH264 / libx264)".to_string(),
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
        Err("Linux PipeWire per-app audio lands in Phase 4; v1 uses Electron audio.".to_string())
    }
    pub fn stop(&self) {}
    pub fn status(&self) -> AudioStatus {
        AudioStatus {
            running: false,
            backend: "pipewire-pending".to_string(),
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
