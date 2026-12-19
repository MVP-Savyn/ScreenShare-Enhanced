#[cfg(windows)]
pub mod windows;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
pub mod linux;

use crate::types::{AudioStatus, AudioTarget, CaptureSource, SystemCapabilities};
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct AudioChunk {
    pub pcm_f32_le: Vec<u8>,
}

pub fn list_sources() -> Result<Vec<CaptureSource>, String> {
    #[cfg(windows)]
    {
        windows::sources::list_sources()
    }
    #[cfg(target_os = "macos")]
    {
        macos::list_sources()
    }
    #[cfg(target_os = "linux")]
    {
        linux::list_sources()
    }
}

pub fn system_capabilities(cloudflared_installed: bool, cloudflared_path: Option<String>, lan_ip: Option<String>) -> SystemCapabilities {
    #[cfg(windows)]
    {
        windows::capabilities(cloudflared_installed, cloudflared_path, lan_ip)
    }
    #[cfg(target_os = "macos")]
    {
        macos::capabilities(cloudflared_installed, cloudflared_path, lan_ip)
    }
    #[cfg(target_os = "linux")]
    {
        linux::capabilities(cloudflared_installed, cloudflared_path, lan_ip)
    }
}

pub struct AudioManager {
    #[cfg(windows)]
    inner: windows::audio::WasapiAudioManager,
    #[cfg(target_os = "macos")]
    inner: macos::StubAudioManager,
    #[cfg(target_os = "linux")]
    inner: linux::StubAudioManager,
}

impl AudioManager {
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            Self { inner: windows::audio::WasapiAudioManager::new() }
        }
        #[cfg(target_os = "macos")]
        {
            Self { inner: macos::StubAudioManager::new() }
        }
        #[cfg(target_os = "linux")]
        {
            Self { inner: linux::StubAudioManager::new() }
        }
    }

    pub fn start(&self, target: AudioTarget) -> Result<AudioStatus, String> {
        self.inner.start(target)
    }

    pub fn stop(&self) {
        self.inner.stop();
    }

    pub fn status(&self) -> AudioStatus {
        self.inner.status()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AudioChunk> {
        self.inner.subscribe()
    }
}
