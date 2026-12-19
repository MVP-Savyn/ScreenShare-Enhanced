//! Cross-platform trait layer isolating OS-specific capture, audio loopback, and HW encoding.
//! Phase 1 implements Windows Win32 source enumeration + WASAPI per-process loopback audio.
//! Phase 3 swaps video capture to WGC/DXGI zero-copy + MFT HW encoder behind these exact traits.
//! Phase 4 plugs in macOS (ScreenCaptureKit + VideoToolbox) and Linux (PipeWire + VA-API).

use crate::types::{AudioTarget, CaptureConfig, CaptureSource, CodecCapability, EncoderConfig};

#[allow(dead_code)]
#[derive(Debug)]
pub struct EncodedPacket {
    pub data: Vec<u8>,
    pub timestamp_us: u64,
    pub keyframe: bool,
}

#[allow(dead_code)]
#[derive(Debug)]
pub enum GpuOrCpuFrame {
    BgraCpu {
        width: u32,
        height: u32,
        stride: u32,
        data: Vec<u8>,
        timestamp_us: u64,
    },
    /// Reserved for Phase 3 zero-copy GPU texture handles (ID3D11Texture2D / CVPixelBuffer / DMABUF).
    #[allow(dead_code)]
    GpuHandle {
        width: u32,
        height: u32,
        handle: u64,
        timestamp_us: u64,
    },
}

#[allow(dead_code)]
pub trait CaptureBackend: Send {
    fn name(&self) -> &'static str;
    fn list_sources(&self) -> Result<Vec<CaptureSource>, String>;
    fn start(&mut self, cfg: CaptureConfig) -> Result<(), String>;
    fn next_frame(&mut self) -> Result<Option<GpuOrCpuFrame>, String>;
    fn stop(&mut self);
}

#[allow(dead_code)]
pub trait AudioCaptureBackend: Send {
    fn name(&self) -> &'static str;
    fn start(&mut self, target: AudioTarget) -> Result<(), String>;
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn stop(&mut self);
}

#[allow(dead_code)]
pub trait EncoderBackend: Send {
    fn name(&self) -> &'static str;
    fn capabilities(&self) -> Vec<CodecCapability>;
    fn configure(&mut self, cfg: EncoderConfig) -> Result<(), String>;
    fn encode(&mut self, frame: &GpuOrCpuFrame, force_keyframe: bool) -> Result<Vec<EncodedPacket>, String>;
    fn set_bitrate(&mut self, bps: u32) -> Result<(), String>;
    fn flush(&mut self);
}
