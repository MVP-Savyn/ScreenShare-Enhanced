use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Screen,
    Window,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSource {
    pub id: String,
    pub kind: SourceKind,
    pub title: String,
    pub pid: u32,
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub is_primary: bool,
    pub hwnd: u64,
    pub process_name: Option<String>,
    pub refresh_hz: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum AudioTarget {
    /// Capture ONLY audio from the target process and its child processes (Win10 20348+).
    IncludeProcessTree { pid: u32 },
    /// Capture ALL system audio EXCEPT the target process tree (e.g., exclude Discord PID → zero echo).
    ExcludeProcessTree { pid: u32 },
    /// Fallback: capture full system loopback.
    SystemLoopback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStartRequest {
    pub target: AudioTarget,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    pub running: bool,
    pub backend: String,
    pub mode: String,
    pub target_pid: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub process_loopback_supported: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCapabilities {
    pub os: String,
    pub arch: String,
    pub os_build: u32,
    pub process_loopback_supported: bool,
    pub cpu_cores: usize,
    pub displays: usize,
    pub cloudflared_installed: bool,
    pub cloudflared_path: Option<String>,
    pub capture_chain: Vec<String>,
    pub encoder_chain: Vec<String>,
    pub lan_ip: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelState {
    pub running: bool,
    pub starting: bool,
    pub binary_installed: bool,
    pub public_url: Option<String>,
    pub ws_url: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomCreateRequest {
    pub host_name: Option<String>,
    pub profile: Option<String>,
    pub source_title: Option<String>,
    pub prefer_tunnel: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomInfo {
    pub room_id: String,
    pub join_token: String,
    pub host_token: String,
    pub host_name: String,
    pub profile: String,
    pub source_title: String,
    pub local_ws_url: String,
    pub lan_ws_url: Option<String>,
    pub public_ws_url: Option<String>,
    pub watch_url: String,
    pub viewer_count: usize,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodecCapability {
    pub mime_type: String,
    pub hardware: bool,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureConfig {
    pub source_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub capture_cursor: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderConfig {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    pub maintain_framerate: bool,
}
