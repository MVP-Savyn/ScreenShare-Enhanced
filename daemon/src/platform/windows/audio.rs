//! WASAPI per-process audio loopback (Windows 10 build 20348+ / Windows 11).
//! - `IncludeProcessTree { pid }`: isolates ONLY the shared window/game's audio.
//! - `ExcludeProcessTree { pid }`: full desktop audio MINUS Discord PID tree (ZERO echo!).
//! - Automatic fallback to standard WASAPI system loopback on older Windows 10 builds.
//! Output format: interleaved stereo 32-bit float PCM at 48 kHz (zero NS/AGC/AEC DSP).

use super::supports_process_loopback;
use crate::platform::AudioChunk;
use crate::types::{AudioStatus, AudioTarget};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::{info, warn};

use windows::core::{implement, Interface, HRESULT, HSTRING, PROPVARIANT};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, BLOB, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

/// Stack-backed PROPVARIANT carrying a VT_BLOB pointer (avoids PropVariantClear freeing stack memory).
#[repr(C)]
struct RawBlobPropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    blob: BLOB,
}

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;

fn float_stereo_48k_format() -> WAVEFORMATEX {
    let bits_per_sample: u16 = 32;
    let block_align = CHANNELS * (bits_per_sample / 8);
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
        nChannels: CHANNELS,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * block_align as u32,
        nBlockAlign: block_align,
        wBitsPerSample: bits_per_sample,
        cbSize: 0,
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    tx: Mutex<Option<mpsc::Sender<Result<IAudioClient, String>>>>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let result = (|| -> Result<IAudioClient, String> {
            let op = activateoperation.ok_or_else(|| "missing activation operation".to_string())?;
            let mut hr = HRESULT(0);
            let mut unk = None;
            unsafe {
                op.GetActivateResult(&mut hr, &mut unk)
                    .map_err(|e| format!("GetActivateResult call failed: {e}"))?;
            }
            if hr.is_err() {
                return Err(format!("ActivateAudioInterfaceAsync HR=0x{:08x}", hr.0 as u32));
            }
            let unk = unk.ok_or_else(|| "activated interface was null".to_string())?;
            unk.cast::<IAudioClient>()
                .map_err(|e| format!("cast to IAudioClient failed: {e}"))
        })();

        if let Ok(mut guard) = self.tx.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(result);
            }
        }
        Ok(())
    }
}

unsafe fn activate_process_loopback_client(pid: u32, include: bool) -> Result<IAudioClient, String> {
    let mut activation_params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: if include {
                    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                } else {
                    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                },
            },
        },
    };

    let raw_pv = RawBlobPropVariant {
        vt: VT_BLOB.0,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        blob: BLOB {
            cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: (&mut activation_params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast::<u8>(),
        },
    };

    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler {
        tx: Mutex::new(Some(tx)),
    }
    .into();

    let pv_ptr = (&raw_pv as *const RawBlobPropVariant).cast::<PROPVARIANT>();
    let _op = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some(pv_ptr),
        &handler,
    )
    .map_err(|e| format!("ActivateAudioInterfaceAsync failed: {e}"))?;

    rx.recv_timeout(Duration::from_secs(5))
        .map_err(|_| "WASAPI process loopback activation timed out".to_string())?
}

unsafe fn activate_system_loopback_client() -> Result<IAudioClient, String> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
    device
        .Activate::<IAudioClient>(CLSCTX_ALL, None)
        .map_err(|e| format!("device.Activate<IAudioClient> failed: {e}"))
}

fn describe_target(target: &AudioTarget) -> (&'static str, u32) {
    match target {
        AudioTarget::IncludeProcessTree { pid } => ("include-process", *pid),
        AudioTarget::ExcludeProcessTree { pid } => ("exclude-process", *pid),
        AudioTarget::SystemLoopback => ("system-loopback", 0),
    }
}

struct CaptureThread {
    stop_flag: Arc<AtomicBool>,
    event_handle: usize,
    join: Option<JoinHandle<()>>,
}

pub struct WasapiAudioManager {
    tx: broadcast::Sender<AudioChunk>,
    state: Arc<Mutex<AudioStatus>>,
    worker: Mutex<Option<CaptureThread>>,
}

impl WasapiAudioManager {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(64);
        let state = Arc::new(Mutex::new(AudioStatus {
            running: false,
            backend: "wasapi".to_string(),
            mode: "idle".to_string(),
            target_pid: 0,
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            process_loopback_supported: supports_process_loopback(),
            last_error: None,
        }));
        Self {
            tx,
            state,
            worker: Mutex::new(None),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AudioChunk> {
        self.tx.subscribe()
    }

    pub fn status(&self) -> AudioStatus {
        self.state.lock().map(|s| s.clone()).unwrap_or(AudioStatus {
            running: false,
            backend: "wasapi".to_string(),
            mode: "error".to_string(),
            target_pid: 0,
            sample_rate: SAMPLE_RATE,
            channels: CHANNELS,
            process_loopback_supported: supports_process_loopback(),
            last_error: Some("state lock poisoned".to_string()),
        })
    }

    pub fn stop(&self) {
        let worker = self.worker.lock().ok().and_then(|mut w| w.take());
        if let Some(mut w) = worker {
            w.stop_flag.store(true, Ordering::SeqCst);
            if w.event_handle != 0 {
                unsafe {
                    let _ = SetEvent(windows::Win32::Foundation::HANDLE(w.event_handle as *mut _));
                }
            }
            if let Some(j) = w.join.take() {
                let _ = j.join();
            }
        }
        if let Ok(mut s) = self.state.lock() {
            s.running = false;
            s.mode = "idle".to_string();
        }
    }

    pub fn start(&self, target: AudioTarget) -> Result<AudioStatus, String> {
        self.stop();

        let (mode_str, target_pid) = describe_target(&target);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = stop_flag.clone();
        let tx = self.tx.clone();
        let state = self.state.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(String, usize), String>>();

        let join = std::thread::Builder::new()
            .name("ss-wasapi-loopback".to_string())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

                let (client, actual_mode) = match target {
                    AudioTarget::IncludeProcessTree { pid } if pid > 0 && supports_process_loopback() => {
                        match activate_process_loopback_client(pid, true) {
                            Ok(c) => (c, "include-process".to_string()),
                            Err(e) => {
                                warn!("Process loopback INCLUDE pid={pid} failed ({e}), falling back to system loopback");
                                match activate_system_loopback_client() {
                                    Ok(c) => (c, "system-loopback-fallback".to_string()),
                                    Err(e2) => {
                                        let _ = ready_tx.send(Err(format!("include failed: {e}; fallback failed: {e2}")));
                                        CoUninitialize();
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    AudioTarget::ExcludeProcessTree { pid } if pid > 0 && supports_process_loopback() => {
                        match activate_process_loopback_client(pid, false) {
                            Ok(c) => (c, "exclude-process".to_string()),
                            Err(e) => {
                                warn!("Process loopback EXCLUDE pid={pid} failed ({e}), falling back to system loopback");
                                match activate_system_loopback_client() {
                                    Ok(c) => (c, "system-loopback-fallback".to_string()),
                                    Err(e2) => {
                                        let _ = ready_tx.send(Err(format!("exclude failed: {e}; fallback failed: {e2}")));
                                        CoUninitialize();
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    _ => match activate_system_loopback_client() {
                        Ok(c) => (c, "system-loopback".to_string()),
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            CoUninitialize();
                            return;
                        }
                    },
                };

                let event = match CreateEventW(None, false, false, None) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("CreateEventW failed: {e}")));
                        CoUninitialize();
                        return;
                    }
                };

                let fmt = float_stereo_48k_format();
                let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                // 20 ms buffer (200_000 * 100ns units) for crisp low latency without underruns
                if let Err(e) = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &fmt, None) {
                    let _ = CloseHandle(event);
                    let _ = ready_tx.send(Err(format!("IAudioClient::Initialize failed: {e}")));
                    CoUninitialize();
                    return;
                }

                if let Err(e) = client.SetEventHandle(event) {
                    let _ = CloseHandle(event);
                    let _ = ready_tx.send(Err(format!("IAudioClient::SetEventHandle failed: {e}")));
                    CoUninitialize();
                    return;
                }

                let capture_client: IAudioCaptureClient = match client.GetService() {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = CloseHandle(event);
                        let _ = ready_tx.send(Err(format!("GetService<IAudioCaptureClient> failed: {e}")));
                        CoUninitialize();
                        return;
                    }
                };

                if let Err(e) = client.Start() {
                    let _ = CloseHandle(event);
                    let _ = ready_tx.send(Err(format!("IAudioClient::Start failed: {e}")));
                    CoUninitialize();
                    return;
                }

                info!(
                    "WASAPI loopback started (mode={}, pid={}, {} Hz, {} ch)",
                    actual_mode, target_pid, SAMPLE_RATE, CHANNELS
                );
                let _ = ready_tx.send(Ok((actual_mode.clone(), event.0 as usize)));

                let bytes_per_frame = (CHANNELS as usize) * 4;
                while !stop_thread.load(Ordering::Relaxed) {
                    let wait = WaitForSingleObject(event, 100);
                    if stop_thread.load(Ordering::Relaxed) {
                        break;
                    }
                    if wait != WAIT_OBJECT_0 {
                        continue;
                    }

                    loop {
                        let packet_len = match capture_client.GetNextPacketSize() {
                            Ok(n) => n,
                            Err(_) => break,
                        };
                        if packet_len == 0 {
                            break;
                        }

                        let mut data_ptr = std::ptr::null_mut();
                        let mut frames_read = 0u32;
                        let mut buf_flags = 0u32;
                        if capture_client
                            .GetBuffer(&mut data_ptr, &mut frames_read, &mut buf_flags, None, None)
                            .is_err()
                        {
                            break;
                        }

                        if frames_read > 0 {
                            let byte_len = frames_read as usize * bytes_per_frame;
                            let pcm = if (buf_flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0
                                || data_ptr.is_null()
                            {
                                vec![0u8; byte_len]
                            } else {
                                std::slice::from_raw_parts(data_ptr, byte_len).to_vec()
                            };
                            let _ = tx.send(AudioChunk { pcm_f32_le: pcm });
                        }

                        let _ = capture_client.ReleaseBuffer(frames_read);
                    }
                }

                let _ = client.Stop();
                let _ = CloseHandle(event);
                if let Ok(mut s) = state.lock() {
                    s.running = false;
                    s.mode = "idle".to_string();
                }
                let _ = HSTRING::new();
                CoUninitialize();
                info!("WASAPI loopback stopped cleanly.");
            })
            .map_err(|e| format!("failed to spawn WASAPI thread: {e}"))?;

        match ready_rx.recv_timeout(Duration::from_secs(7)) {
            Ok(Ok((actual_mode, event_handle))) => {
                if let Ok(mut s) = self.state.lock() {
                    s.running = true;
                    s.mode = actual_mode;
                    s.target_pid = target_pid;
                    s.last_error = None;
                }
                if let Ok(mut w) = self.worker.lock() {
                    *w = Some(CaptureThread {
                        stop_flag,
                        event_handle,
                        join: Some(join),
                    });
                }
                Ok(self.status())
            }
            Ok(Err(err)) => {
                stop_flag.store(true, Ordering::SeqCst);
                let _ = join.join();
                if let Ok(mut s) = self.state.lock() {
                    s.running = false;
                    s.mode = mode_str.to_string();
                    s.target_pid = target_pid;
                    s.last_error = Some(err.clone());
                }
                Err(err)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::SeqCst);
                Err("WASAPI startup timed out".to_string())
            }
        }
    }
}

impl Drop for WasapiAudioManager {
    fn drop(&mut self) {
        self.stop();
    }
}
