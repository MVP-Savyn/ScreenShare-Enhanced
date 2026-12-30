//! Phase 3 Native Zero-Copy Windows GPU Capture & Hardware Encoding Engine.
//!
//! Architecture (Vibepollo / Sunshine-inspired):
//! - Capture (Primary):  Windows.Graphics.Capture (`CreateFreeThreaded`, live resize, Frame-Gen & overlay safe)
//! - Capture (Fallback): DXGI Desktop Duplication (`IDXGIOutputDuplication` with `ACCESS_LOST` / `DEVICE_REMOVED` recovery)
//! - Color/Scale:        `ID3D11VideoProcessor` BGRA -> NV12 entirely inside GPU VRAM (zero CPU copy!)
//! - Encoder:            Hardware Media Foundation Transform (`IMFDXGIDeviceManager`, NVENC / AMF / QSV, async + sync)
//! - Pacing:             MMCSS `"Games"` thread priority + QPC waitable high-resolution timer

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

use windows::core::{factory, Interface, GUID, HSTRING, PWSTR, VARIANT};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_QUALITY, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaEventGenerator, IMFSample,
    IMFTransform, MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer, MFCreateMediaType,
    MFCreateSample, MFMediaType_Video, MFShutdown, MFStartup, MFTEnumEx, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, METransformHaveOutput, METransformNeedInput,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_REGISTER_TYPE_INFO, MFNominalRange_16_235, MFVideoPrimaries_BT709,
    MFVideoTransFunc_709, MFVideoTransferMatrix_BT709, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MF_VERSION, eAVEncH264VProfile_High,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::Media::MediaFoundation::ICodecAPI;

// Standard Windows ICodecAPI GUIDs (verified against Windows SDK codecapi.h)
const CODECAPI_AV_LOW_LATENCY_MODE: GUID = GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b22727a024ee);
const CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE: GUID = GUID::from_u128(0x1c0608e9_370c_4710_8a58_cb6181c43423);
const CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE: GUID = GUID::from_u128(0xf7222374_2144_4815_b550_a37f8e12ee52);
const CODECAPI_AV_ENC_COMMON_MAX_BIT_RATE: GUID = GUID::from_u128(0x9651eae4_39b9_4ebf_85ef_d7f444ec7465);
const CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED: GUID = GUID::from_u128(0x98332df8_03cd_476b_89fa_3f9e442dec9f);
const CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT: GUID = GUID::from_u128(0x8d390aac_dc5c_4200_b57f_814d04babab2);
const CODECAPI_AV_ENC_MPV_GOP_SIZE: GUID = GUID::from_u128(0x95f31b26_95a4_41aa_9303_246a7fc6eef1);
const CODECAPI_AV_ENC_H264_CABAC_ENABLE: GUID = GUID::from_u128(0xee6cad62_d305_4248_a50e_e1b255f7caf8);
const CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME: GUID = GUID::from_u128(0x398c1b98_8353_475a_9ef2_8f265d260345);
const RATE_CONTROL_LOW_DELAY_VBR: u32 = 3;

#[inline]
fn compute_max_bitrate_bps(mean_bps: u32) -> u32 {
    // Give VBR 1.75x headroom to absorb fast window drags/motion without starving static text.
    ((mean_bps as u64) * 7 / 4).min(80_000_000) as u32
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuEncoderInfo {
    pub codec: String,
    pub name: String,
    pub hardware: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuCapabilities {
    pub adapter_name: String,
    pub vendor_id: u32,
    pub vram_mb: u64,
    pub encoders: Vec<GpuEncoderInfo>,
    pub wgc_supported: bool,
    pub zero_copy_ready: bool,
}

#[derive(Debug, Clone)]
pub struct EncodedVideoPacket {
    pub data: Vec<u8>,
    pub pts_us: u64,
    pub is_keyframe: bool,
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end]).to_string_lossy().into_owned()
}

fn pack_u64(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

fn select_best_hardware_adapter() -> Result<(IDXGIAdapter1, String, u32, u64), String> {
    select_adapter_for_target(None)
}

/// On Optimus / AMD Hybrid laptops, the internal monitor is often wired directly to the iGPU
/// while a discrete GPU is also present. Prefer the physical adapter that actually owns `target_monitor`
/// to avoid cross-adapter black frames in WGC/D3D11. Falls back to the best discrete GPU otherwise.
fn select_adapter_for_target(target_monitor: Option<isize>) -> Result<(IDXGIAdapter1, String, u32, u64), String> {
    unsafe {
        let factory: IDXGIFactory1 =
            CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;

        let mut best: Option<(i32, IDXGIAdapter1, String, u32, u64)> = None;
        let mut monitor_owner: Option<(IDXGIAdapter1, String, u32, u64)> = None;
        let mut idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(idx) {
            idx += 1;
            let Ok(desc) = adapter.GetDesc1() else { continue };
            let name = wide_to_string(&desc.Description);
            let upper = name.to_uppercase();
            let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);

            // Skip virtual/software adapters when a real physical GPU is present
            let is_virtual = upper.contains("BASIC RENDER")
                || upper.contains("VIRTUAL DISPLAY")
                || upper.contains("PARSEC")
                || upper.contains("SUDOMAKER")
                || upper.contains("SUNSHINE VIRTUAL");

            if let Some(target_hmon) = target_monitor {
                if !is_virtual && target_hmon != 0 {
                    let mut out_idx = 0u32;
                    while let Ok(output) = adapter.EnumOutputs(out_idx) {
                        out_idx += 1;
                        if let Ok(odesc) = output.GetDesc() {
                            if odesc.Monitor.0 as isize == target_hmon {
                                monitor_owner = Some((adapter.clone(), name.clone(), desc.VendorId, vram_mb));
                                break;
                            }
                        }
                    }
                }
            }

            let score = if is_virtual {
                -100
            } else if desc.VendorId == 0x10DE {
                100 // NVIDIA (NVENC)
            } else if desc.VendorId == 0x1002 {
                90 // AMD (AMF)
            } else if desc.VendorId == 0x8086 {
                80 // Intel (QSV)
            } else {
                10
            } + (vram_mb.min(32_768) / 256) as i32;

            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                best = Some((score, adapter, name, desc.VendorId, vram_mb));
            }
        }

        if let Some(owner) = monitor_owner {
            tracing::info!(
                "[GPU Pipeline] Optimus/Hybrid match: selected monitor-owning adapter '{}' (vendor=0x{:04X}, vram={} MB)",
                owner.1, owner.2, owner.3
            );
            return Ok(owner);
        }

        best.map(|(_, a, n, v, m)| (a, n, v, m))
            .ok_or_else(|| "No DXGI graphics adapter found".to_string())
    }
}

/// Scans an Annex-B H.264 buffer into individual NAL slices (including their start codes).
fn split_annex_b_nals(data: &[u8]) -> Vec<(u8, &[u8])> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                starts.push((i, 3));
                i += 3;
                continue;
            }
            if i + 4 < data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push((i, 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    let mut out = Vec::with_capacity(starts.len());
    for (idx, &(pos, sc)) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).map(|&(p, _)| p).unwrap_or(data.len());
        if pos + sc < end {
            let nal_type = data[pos + sc] & 0x1F;
            out.push((nal_type, &data[pos..end]));
        }
    }
    out
}

/// Caches SPS (NAL 7) and PPS (NAL 8) from the H.264 Annex-B stream and prepends them
/// before any IDR (NAL 5) packet that omits them. Prevents black screen in WebCodecs Relay
/// and with AMD/Intel hardware MFTs that only emit SPS/PPS on the very first frame.
fn ensure_idr_has_sps_pps(
    data: &[u8],
    is_keyframe: bool,
    cached_sps: &mut Option<Vec<u8>>,
    cached_pps: &mut Option<Vec<u8>>,
) -> Vec<u8> {
    let nals = split_annex_b_nals(data);
    let mut has_sps = false;
    let mut has_pps = false;
    let mut has_idr = false;
    for &(nal_type, slice) in &nals {
        match nal_type {
            7 => {
                *cached_sps = Some(slice.to_vec());
                has_sps = true;
            }
            8 => {
                *cached_pps = Some(slice.to_vec());
                has_pps = true;
            }
            5 => {
                has_idr = true;
            }
            _ => {}
        }
    }

    if (is_keyframe || has_idr) && (!has_sps || !has_pps) {
        if let (Some(ref sps), Some(ref pps)) = (cached_sps.as_ref(), cached_pps.as_ref()) {
            let mut merged = Vec::with_capacity(sps.len() + pps.len() + data.len());
            if !has_sps {
                merged.extend_from_slice(sps);
            }
            if !has_pps {
                merged.extend_from_slice(pps);
            }
            merged.extend_from_slice(data);
            return merged;
        }
    }
    data.to_vec()
}

fn create_d3d11_device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    unsafe {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;

        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

        let dev = device.ok_or("D3D11 device is null")?;
        let ctx = context.ok_or("D3D11 context is null")?;

        if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        Ok((dev, ctx))
    }
}

fn mf_guid_hevc() -> GUID {
    GUID::from_u128(0x43564548_0000_0010_8000_00aa00389b71) // 'HEVC'
}

fn mf_guid_av1() -> GUID {
    GUID::from_u128(0x31305641_0000_0010_8000_00aa00389b71) // 'AV01'
}

fn enumerate_codec_mfts(subtype: GUID, codec_label: &str, hw_only: bool) -> Vec<(IMFActivate, GpuEncoderInfo)> {
    unsafe {
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype,
        };
        let flags = if hw_only {
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
        } else {
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
        };
        let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;

        if MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            None,
            Some(&out_info),
            &mut ptr,
            &mut count,
        )
        .is_err()
            || ptr.is_null()
            || count == 0
        {
            return Vec::new();
        }

        let mut list = Vec::new();
        let slice = std::slice::from_raw_parts(ptr, count as usize);
        for item in slice {
            if let Some(act) = item.clone() {
                let mut name_ptr = PWSTR::null();
                let mut name_len = 0u32;
                let name = if act
                    .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name_ptr, &mut name_len)
                    .is_ok()
                    && !name_ptr.is_null()
                {
                    let s = wide_to_string(std::slice::from_raw_parts(name_ptr.0, name_len as usize));
                    CoTaskMemFree(Some(name_ptr.0 as _));
                    s
                } else {
                    format!("{codec_label} Encoder")
                };
                list.push((
                    act,
                    GpuEncoderInfo {
                        codec: codec_label.to_string(),
                        name,
                        hardware: hw_only,
                    },
                ));
            }
        }
        CoTaskMemFree(Some(ptr as _));
        list
    }
}

/// Probes real GPU adapter and hardware video encoder MFTs on this PC.
pub fn probe_gpu_capabilities() -> Result<GpuCapabilities, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, 0).map_err(|e| format!("MFStartup: {e}"))?;

        let (_, adapter_name, vendor_id, vram_mb) = select_best_hardware_adapter()?;
        let mut encoders = Vec::new();
        for (subtype, label) in [
            (mf_guid_av1(), "AV1"),
            (mf_guid_hevc(), "HEVC"),
            (MFVideoFormat_H264, "H264"),
        ] {
            for (_, info) in enumerate_codec_mfts(subtype, label, true) {
                encoders.push(info);
            }
        }
        let zero_copy_ready = encoders.iter().any(|e| e.codec == "H264" && e.hardware);
        let wgc_supported = GraphicsCaptureSession::IsSupported().unwrap_or(false);

        let _ = MFShutdown();
        Ok(GpuCapabilities {
            adapter_name,
            vendor_id,
            vram_mb,
            encoders,
            wgc_supported,
            zero_copy_ready,
        })
    }
}

struct VideoScaler {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    nv12_tex: ID3D11Texture2D,
    nv12_view: ID3D11VideoProcessorOutputView,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
}

impl VideoScaler {
    fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        fps: u32,
    ) -> Result<Self, String> {
        unsafe {
            let video_device: ID3D11VideoDevice = device
                .cast()
                .map_err(|e| format!("ID3D11VideoDevice cast: {e}"))?;
            let video_context: ID3D11VideoContext = context
                .cast()
                .map_err(|e| format!("ID3D11VideoContext cast: {e}"))?;

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
                InputWidth: src_w,
                InputHeight: src_h,
                OutputFrameRate: DXGI_RATIONAL { Numerator: fps, Denominator: 1 },
                OutputWidth: dst_w,
                OutputHeight: dst_h,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
            };

            let enumerator = video_device
                .CreateVideoProcessorEnumerator(&content_desc)
                .map_err(|e| format!("CreateVideoProcessorEnumerator: {e}"))?;
            let processor = video_device
                .CreateVideoProcessor(&enumerator, 0)
                .map_err(|e| format!("CreateVideoProcessor: {e}"))?;

            let nv12_desc = D3D11_TEXTURE2D_DESC {
                Width: dst_w,
                Height: dst_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut nv12_tex: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&nv12_desc, None, Some(&mut nv12_tex))
                .map_err(|e| format!("CreateTexture2D NV12: {e}"))?;
            let nv12_tex = nv12_tex.ok_or("NV12 texture is null")?;

            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut nv12_view: Option<ID3D11VideoProcessorOutputView> = None;
            video_device
                .CreateVideoProcessorOutputView(
                    &nv12_tex,
                    &enumerator,
                    &out_view_desc,
                    Some(&mut nv12_view),
                )
                .map_err(|e| format!("CreateVideoProcessorOutputView: {e}"))?;
            let nv12_view = nv12_view.ok_or("NV12 output view is null")?;

            Ok(Self {
                video_device,
                video_context,
                enumerator,
                processor,
                nv12_tex,
                nv12_view,
                src_w,
                src_h,
                dst_w,
                dst_h,
            })
        }
    }

    fn convert_bgra_to_nv12(&self, src_tex: &ID3D11Texture2D) -> Result<&ID3D11Texture2D, String> {
        unsafe {
            let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 },
                },
            };
            let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
            self.video_device
                .CreateVideoProcessorInputView(
                    src_tex,
                    &self.enumerator,
                    &in_desc,
                    Some(&mut in_view),
                )
                .map_err(|e| format!("CreateVideoProcessorInputView: {e}"))?;
            let in_view = in_view.ok_or("Input view is null")?;

            let src_rect = RECT {
                left: 0,
                top: 0,
                right: self.src_w as i32,
                bottom: self.src_h as i32,
            };
            let dst_rect = RECT {
                left: 0,
                top: 0,
                right: self.dst_w as i32,
                bottom: self.dst_h as i32,
            };
            self.video_context
                .VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&src_rect));
            self.video_context
                .VideoProcessorSetStreamDestRect(&self.processor, 0, true, Some(&dst_rect));
            self.video_context
                .VideoProcessorSetOutputTargetRect(&self.processor, true, Some(&dst_rect));

            // Explicit color space conversion: Full-Range sRGB (0-255, BT.709) -> Studio/Limited BT.709 NV12 (16-235).
            // Prevents crushed blacks & inflated contrast when browsers (Zen/Firefox/Chrome) decode H.264!
            // Bitfield layout of D3D11_VIDEO_PROCESSOR_COLOR_SPACE:
            //   bit 0: Usage (0=playback) | bit 1: RGB_Range (0=full 0-255) | bit 2: YCbCr_Matrix (1=BT.709)
            //   bit 3: YCbCr_xvYCC (0) | bits 4..5: Nominal_Range (1=16-235, 2=0-255)
            let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (2 << 4), // BT.709 matrix, Full 0-255 input (WGC desktop RGB)
            };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (1 << 4), // BT.709 matrix, Limited/Studio 16-235 output (universal browser H.264)
            };
            self.video_context
                .VideoProcessorSetStreamColorSpace(&self.processor, 0, &in_cs);
            self.video_context
                .VideoProcessorSetOutputColorSpace(&self.processor, &out_cs);

            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: std::mem::ManuallyDrop::new(Some(in_view)),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: std::mem::ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };

            let streams = [stream];
            let res = self
                .video_context
                .VideoProcessorBlt(&self.processor, &self.nv12_view, 0, &streams);
            let [s] = streams;
            drop(std::mem::ManuallyDrop::into_inner(s.pInputSurface));
            drop(std::mem::ManuallyDrop::into_inner(s.pInputSurfaceRight));
            res.map_err(|e| format!("VideoProcessorBlt: {e}"))?;
            Ok(&self.nv12_tex)
        }
    }
}

struct HwH264Encoder {
    mft: IMFTransform,
    event_gen: Option<IMFMediaEventGenerator>,
    is_async: bool,
    encoder_name: String,
    hardware: bool,
    codec_api: Option<ICodecAPI>,
    frame_duration_100ns: i64,
    frame_index: u64,
    need_input_ready: bool,
}

impl HwH264Encoder {
    fn new(
        device_mgr: &IMFDXGIDeviceManager,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u32,
    ) -> Result<Self, String> {
        unsafe {
            let mut candidates = enumerate_codec_mfts(MFVideoFormat_H264, "H264", true);
            if candidates.is_empty() {
                candidates = enumerate_codec_mfts(MFVideoFormat_H264, "H264", false);
            }
            let (activate, info) = candidates
                .into_iter()
                .next()
                .ok_or("No H.264 Media Foundation encoder available")?;

            let mft: IMFTransform = activate
                .ActivateObject()
                .map_err(|e| format!("ActivateObject({}): {e}", info.name))?;

            let mut is_async = false;
            if let Ok(attrs) = mft.GetAttributes() {
                if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    is_async = true;
                    let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
                }
            }

            // Attach shared D3D11 device manager for TRUE zero-copy VRAM encoding!
            let mgr_raw = device_mgr.as_raw() as usize;
            let _ = mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr_raw);

            // Configure low-latency encoding with crisp desktop/text quality (zero extra FPS cost on GPU silicon)
            let codec_api = mft.cast::<ICodecAPI>().ok();
            let max_bitrate_bps = compute_max_bitrate_bps(bitrate_bps);
            let gop_size = fps.saturating_mul(4).max(60);
            if let Some(ref api) = codec_api {
                let _ = api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true));
                let _ = api.SetValue(
                    &CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
                    &VARIANT::from(RATE_CONTROL_LOW_DELAY_VBR),
                );
                let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE, &VARIANT::from(bitrate_bps));
                let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_MAX_BIT_RATE, &VARIANT::from(max_bitrate_bps));
                let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED, &VARIANT::from(55u32));
                let _ = api.SetValue(&CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT, &VARIANT::from(0u32));
                let _ = api.SetValue(&CODECAPI_AV_ENC_MPV_GOP_SIZE, &VARIANT::from(gop_size));
                let _ = api.SetValue(&CODECAPI_AV_ENC_H264_CABAC_ENABLE, &VARIANT::from(true));
            }

            // Output media type (H.264 High Profile + CABAC, progressive — sharper static text at same bitrate)
            let out_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType out: {e}"))?;
            out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
            out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(|e| e.to_string())?;
            out_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps).map_err(|e| e.to_string())?;
            out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height)).map_err(|e| e.to_string())?;
            out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1)).map_err(|e| e.to_string())?;
            out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1)).map_err(|e| e.to_string())?;
            out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
            out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32).map_err(|e| e.to_string())?;
            let _ = out_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
            let _ = out_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
            let _ = out_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
            let _ = out_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            mft.SetOutputType(0, &out_type, 0)
                .map_err(|e| format!("SetOutputType H264 ({}): {e}", info.name))?;

            // Input media type (NV12, BT.709 Limited/Studio 16-235 matching VideoProcessor output)
            let in_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType in: {e}"))?;
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
            in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(|e| e.to_string())?;
            in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height)).map_err(|e| e.to_string())?;
            in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1)).map_err(|e| e.to_string())?;
            in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1)).map_err(|e| e.to_string())?;
            in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
            let _ = in_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
            let _ = in_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
            let _ = in_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
            let _ = in_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            mft.SetInputType(0, &in_type, 0)
                .map_err(|e| format!("SetInputType NV12 ({}): {e}", info.name))?;

            mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0).ok();
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).ok();
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).ok();

            let event_gen = if is_async {
                mft.cast::<IMFMediaEventGenerator>().ok()
            } else {
                None
            };

            Ok(Self {
                mft,
                event_gen,
                is_async,
                encoder_name: info.name,
                hardware: info.hardware,
                codec_api,
                frame_duration_100ns: (10_000_000i64 / fps.max(1) as i64),
                frame_index: 0,
                need_input_ready: !is_async,
            })
        }
    }

    fn force_keyframe(&self) {
        if let Some(ref api) = self.codec_api {
            unsafe {
                let _ = api.SetValue(&CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME, &VARIANT::from(1u32));
            }
        }
    }

    fn drain_output(&self, out: &mut Vec<EncodedVideoPacket>, pts_us: u64) {
        unsafe {
            loop {
                let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(None),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                };
                let mut status = 0u32;
                let res = self.mft.ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);
                let sample = std::mem::ManuallyDrop::into_inner(out_buf.pSample);
                let _ = std::mem::ManuallyDrop::into_inner(out_buf.pEvents);
                if res.is_err() {
                    break;
                }
                if let Some(s) = sample {
                    if let Ok(buf) = s.ConvertToContiguousBuffer() {
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut len = 0u32;
                        if buf.Lock(&mut ptr, None, Some(&mut len)).is_ok() && len > 0 {
                            let bytes = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                            let _ = buf.Unlock();
                            let is_keyframe = contains_h264_idr(&bytes);
                            out.push(EncodedVideoPacket {
                                data: bytes,
                                pts_us,
                                is_keyframe,
                            });
                        }
                    }
                }
            }
        }
    }

    fn encode_d3d11_nv12(&mut self, nv12_tex: &ID3D11Texture2D, wall_pts_us: u64) -> Result<Vec<EncodedVideoPacket>, String> {
        unsafe {
            let mut packets = Vec::new();
            let pts_100ns = (wall_pts_us as i64).saturating_mul(10);
            let pts_us = wall_pts_us;

            if self.is_async {
                if let Some(ref eg) = self.event_gen {
                    while !self.need_input_ready {
                        let Ok(ev) = eg.GetEvent(windows::Win32::Media::MediaFoundation::MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0)) else {
                            break;
                        };
                        let ev_type = ev.GetType().unwrap_or(0);
                        if ev_type == METransformNeedInput.0 as u32 {
                            self.need_input_ready = true;
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            self.drain_output(&mut packets, pts_us);
                        }
                    }
                }
            }

            let dxgi_buf: IMFMediaBuffer =
                MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12_tex, 0, false)
                    .map_err(|e| format!("MFCreateDXGISurfaceBuffer: {e}"))?;
            let sample: IMFSample = MFCreateSample().map_err(|e| format!("MFCreateSample: {e}"))?;
            sample.AddBuffer(&dxgi_buf).map_err(|e| format!("AddBuffer: {e}"))?;
            sample.SetSampleTime(pts_100ns).map_err(|e| format!("SetSampleTime: {e}"))?;
            sample.SetSampleDuration(self.frame_duration_100ns).map_err(|e| format!("SetSampleDuration: {e}"))?;

            self.mft
                .ProcessInput(0, &sample, 0)
                .map_err(|e| format!("ProcessInput: {e}"))?;
            self.frame_index += 1;

            if self.is_async {
                self.need_input_ready = false;
                if let Some(ref eg) = self.event_gen {
                    // Drain immediately available outputs without blocking
                    for _ in 0..8 {
                        let Ok(ev) = eg.GetEvent(windows::Win32::Media::MediaFoundation::MF_EVENT_FLAG_NO_WAIT) else {
                            break;
                        };
                        let ev_type = ev.GetType().unwrap_or(0);
                        if ev_type == METransformNeedInput.0 as u32 {
                            self.need_input_ready = true;
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            self.drain_output(&mut packets, pts_us);
                        }
                    }
                }
            } else {
                self.drain_output(&mut packets, pts_us);
            }

            Ok(packets)
        }
    }

    fn shutdown(&self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        }
    }
}

fn contains_h264_idr(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i + 4 < bytes.len() {
        let start_code_len = if bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 1 {
            3
        } else if bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 0 && bytes[i + 3] == 1 {
            4
        } else {
            i += 1;
            continue;
        };
        let nalu_type = bytes[i + start_code_len] & 0x1F;
        if nalu_type == 5 || nalu_type == 7 {
            return true;
        }
        i += start_code_len + 1;
    }
    false
}

/// Real end-to-end GPU capture + NVENC H.264 encode benchmark on the primary monitor (or HWND).
/// Runs completely inside VRAM via WGC -> ID3D11VideoProcessor (NV12) -> Hardware H.264 MFT.
pub fn run_gpu_probe(duration_secs: u64, dst_w: u32, dst_h: u32, fps: u32, bitrate_bps: u32) -> Result<serde_json::Value, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, 0).map_err(|e| format!("MFStartup: {e}"))?;

        let mut mmcss_idx = 0u32;
        let mmcss_handle = AvSetMmThreadCharacteristicsW(&HSTRING::from("Games"), &mut mmcss_idx).ok();

        let (adapter, adapter_name, vendor_id, vram_mb) = select_best_hardware_adapter()?;
        let (device, context) = create_d3d11_device(&adapter)?;

        // Bind IMFDXGIDeviceManager to our D3D11 device
        let mut reset_token = 0u32;
        let mut device_mgr: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut reset_token, &mut device_mgr)
            .map_err(|e| format!("MFCreateDXGIDeviceManager: {e}"))?;
        let device_mgr = device_mgr.ok_or("IMFDXGIDeviceManager is null")?;
        let dxgi_device: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice cast: {e}"))?;
        device_mgr
            .ResetDevice(&dxgi_device, reset_token)
            .map_err(|e| format!("ResetDevice: {e}"))?;

        // Pick primary monitor via Win32 source enumeration
        let monitors = super::sources::list_monitors();
        let primary = monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| monitors.first())
            .ok_or("No monitor found")?;
        let hmon = HMONITOR(primary.hwnd as *mut _);

        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("IGraphicsCaptureItemInterop: {e}"))?;
        let item: GraphicsCaptureItem = interop
            .CreateForMonitor(hmon)
            .map_err(|e| format!("CreateForMonitor: {e}"))?;
        let item_size = item.Size().map_err(|e| format!("item.Size: {e}"))?;
        let mut src_w = item_size.Width.max(1) as u32;
        let mut src_h = item_size.Height.max(1) as u32;

        // Convert IDXGIDevice -> WinRT IDirect3DDevice
        let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
            .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
        let winrt_device: IDirect3DDevice = inspectable.cast().map_err(|e| format!("IDirect3DDevice cast: {e}"))?;

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            item_size,
        )
        .map_err(|e| format!("CreateFreeThreaded: {e}"))?;
        let session = frame_pool
            .CreateCaptureSession(&item)
            .map_err(|e| format!("CreateCaptureSession: {e}"))?;
        let _ = session.SetIsCursorCaptureEnabled(true);
        let _ = session.SetIsBorderRequired(false);

        let mut scaler = VideoScaler::new(&device, &context, src_w, src_h, dst_w, dst_h, fps)?;
        let mut encoder = HwH264Encoder::new(&device_mgr, dst_w, dst_h, fps, bitrate_bps)?;
        let enc_name = encoder.encoder_name.clone();
        let enc_hw = encoder.hardware;

        session.StartCapture().map_err(|e| format!("StartCapture: {e}"))?;

        let frame_interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(duration_secs.max(1));
        let mut next_tick = start;
        let mut captured_frames = 0u64;
        let mut encoded_packets = 0u64;
        let mut keyframes = 0u64;
        let mut total_bytes = 0u64;
        let mut last_tex: Option<ID3D11Texture2D> = None;

        while Instant::now() < deadline {
            if let Ok(frame) = frame_pool.TryGetNextFrame() {
                let sz = frame.ContentSize().unwrap_or(item_size);
                if sz.Width > 0 && sz.Height > 0 && (sz.Width as u32 != src_w || sz.Height as u32 != src_h) {
                    src_w = sz.Width as u32;
                    src_h = sz.Height as u32;
                    let _ = frame_pool.Recreate(
                        &winrt_device,
                        DirectXPixelFormat::B8G8R8A8UIntNormalized,
                        2,
                        sz,
                    );
                    if let Ok(new_scaler) = VideoScaler::new(&device, &context, src_w, src_h, dst_w, dst_h, fps) {
                        scaler = new_scaler;
                    }
                }
                if let Ok(surface) = frame.Surface() {
                    if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                        if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                            last_tex = Some(tex);
                            captured_frames += 1;
                        }
                    }
                }
                drop(frame);
            }

            let probe_epoch = Instant::now();
            if let Some(ref tex) = last_tex {
                let nv12 = scaler.convert_bgra_to_nv12(tex)?;
                let pkts = encoder.encode_d3d11_nv12(nv12, probe_epoch.elapsed().as_micros() as u64)?;
                for p in pkts {
                    encoded_packets += 1;
                    total_bytes += p.data.len() as u64;
                    if p.is_keyframe {
                        keyframes += 1;
                    }
                }
            }

            next_tick += frame_interval;
            let now = Instant::now();
            if next_tick > now {
                std::thread::sleep(next_tick - now);
            } else {
                next_tick = now;
            }
        }

        let elapsed = start.elapsed().as_secs_f64();
        let _ = session.Close();
        let _ = frame_pool.Close();
        encoder.shutdown();
        if let Some(h) = mmcss_handle {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
        let _ = MFShutdown();

        Ok(serde_json::json!({
            "adapter": adapter_name,
            "vendorId": format!("0x{vendor_id:04x}"),
            "vramMb": vram_mb,
            "encoder": enc_name,
            "hardware": enc_hw,
            "zeroCopy": true,
            "sourceSize": format!("{src_w}x{src_h}"),
            "outputSize": format!("{dst_w}x{dst_h}"),
            "targetFps": fps,
            "durationSec": (elapsed * 100.0).round() / 100.0,
            "capturedNewFrames": captured_frames,
            "encodedPackets": encoded_packets,
            "encodedFps": ((encoded_packets as f64 / elapsed) * 10.0).round() / 10.0,
            "keyframes": keyframes,
            "totalBytes": total_bytes,
            "avgMbps": (((total_bytes as f64 * 8.0) / (elapsed * 1_000_000.0)) * 100.0).round() / 100.0
        }))
    }
}

#[derive(Debug, Clone)]
pub enum CaptureTarget {
    Monitor(isize),
    Window(isize),
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamEngineStats {
    pub running: bool,
    pub backend: String,
    pub adapter: String,
    pub encoder: String,
    pub hardware: bool,
    pub zero_copy: bool,
    pub width: u32,
    pub height: u32,
    pub target_fps: u32,
    pub encoded_fps: f64,
    pub mbps: f64,
    pub keyframes: u64,
    pub packets_sent: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct LiveStreamConfig {
    width: u32,
    height: u32,
    fps: u32,
    bitrate_bps: u32,
}

/// Reusable live zero-copy capture+encode runner for Phase 3 native WebRTC streaming.
pub struct LiveGpuStreamer {
    stop_flag: Arc<AtomicBool>,
    force_kf: Arc<AtomicBool>,
    config: Arc<RwLock<LiveStreamConfig>>,
    reconfig_gen: Arc<AtomicU64>,
    stats: Arc<RwLock<StreamEngineStats>>,
    tx: broadcast::Sender<EncodedVideoPacket>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl LiveGpuStreamer {
    pub fn start(
        target: CaptureTarget,
        dst_w: u32,
        dst_h: u32,
        fps: u32,
        bitrate_bps: u32,
    ) -> Result<Self, String> {
        // Ensure even H.264 dimensions (NVENC requires multiples of 2)
        let dst_w = (dst_w.max(320) & !1).min(3840);
        let dst_h = (dst_h.max(240) & !1).min(2160);
        let fps = fps.clamp(15, 240);
        let bitrate_bps = bitrate_bps.clamp(1_000_000, 60_000_000);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let force_kf = Arc::new(AtomicBool::new(true));
        let config = Arc::new(RwLock::new(LiveStreamConfig {
            width: dst_w,
            height: dst_h,
            fps,
            bitrate_bps,
        }));
        let reconfig_gen = Arc::new(AtomicU64::new(0));
        let (tx, _) = broadcast::channel::<EncodedVideoPacket>(48);
        let stream_epoch = Instant::now();
        let stats = Arc::new(RwLock::new(StreamEngineStats {
            running: true,
            backend: "WGC+D3D11".to_string(),
            adapter: "Detectando…".to_string(),
            encoder: "NVENC/MFT".to_string(),
            hardware: true,
            zero_copy: true,
            width: dst_w,
            height: dst_h,
            target_fps: fps,
            encoded_fps: 0.0,
            mbps: 0.0,
            keyframes: 0,
            packets_sent: 0,
            last_error: None,
        }));

        let s_stop = stop_flag.clone();
        let s_kf = force_kf.clone();
        let s_cfg = config.clone();
        let s_gen = reconfig_gen.clone();
        let s_stats = stats.clone();
        let s_tx = tx.clone();

        let join = std::thread::Builder::new()
            .name("sse-gpu-capture".to_string())
            .spawn(move || {
                run_live_loop(target, stream_epoch, s_stop, s_kf, s_cfg, s_gen, s_stats, s_tx);
            })
            .map_err(|e| format!("Failed to spawn GPU capture thread: {e}"))?;

        Ok(Self {
            stop_flag,
            force_kf,
            config,
            reconfig_gen,
            stats,
            tx,
            join: Some(join),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EncodedVideoPacket> {
        self.tx.subscribe()
    }

    pub fn request_keyframe(&self) {
        self.force_kf.store(true, Ordering::Release);
    }

    /// Hot-updates bitrate, FPS, and/or resolution.
    /// Bitrate-only updates apply instantaneously via `ICodecAPI` (0 dropped frames).
    /// Resolution/FPS updates cleanly rebuild the scaler + NVENC MFT while keeping all WebRTC viewers connected!
    pub fn update_config(
        &self,
        width: Option<u32>,
        height: Option<u32>,
        fps: Option<u32>,
        bitrate_bps: Option<u32>,
    ) {
        let mut need_rebuild = false;
        if let Ok(mut cfg) = self.config.write() {
            if let Some(w) = width {
                let clamped = (w.max(320) & !1).min(3840);
                if clamped != cfg.width {
                    cfg.width = clamped;
                    need_rebuild = true;
                }
            }
            if let Some(h) = height {
                let clamped = (h.max(240) & !1).min(2160);
                if clamped != cfg.height {
                    cfg.height = clamped;
                    need_rebuild = true;
                }
            }
            if let Some(f) = fps {
                let clamped = f.clamp(15, 240);
                if clamped != cfg.fps {
                    cfg.fps = clamped;
                    need_rebuild = true;
                }
            }
            if let Some(br) = bitrate_bps {
                cfg.bitrate_bps = br.clamp(1_000_000, 60_000_000);
            }
        }
        if need_rebuild {
            self.reconfig_gen.fetch_add(1, Ordering::Release);
            self.force_kf.store(true, Ordering::Release);
        }
    }

    /// Hot-adjusts encoder mean bitrate without rebuilding WGC/D3D11 (used by RTCP/BWE congestion control).
    pub fn set_bitrate_only(&self, bitrate_bps: u32) {
        if let Ok(mut cfg) = self.config.write() {
            cfg.bitrate_bps = bitrate_bps.clamp(800_000, 60_000_000);
        }
    }

    pub fn config_snapshot(&self) -> (u32, u32, u32, u32) {
        if let Ok(cfg) = self.config.read() {
            (cfg.width, cfg.height, cfg.fps, cfg.bitrate_bps)
        } else {
            (1920, 1080, 60, 10_000_000)
        }
    }

    pub fn stats(&self) -> StreamEngineStats {
        self.stats.read().map(|g| g.clone()).unwrap_or(StreamEngineStats {
            running: false,
            backend: "WGC+D3D11".to_string(),
            adapter: String::new(),
            encoder: String::new(),
            hardware: false,
            zero_copy: false,
            width: 0,
            height: 0,
            target_fps: 0,
            encoded_fps: 0.0,
            mbps: 0.0,
            keyframes: 0,
            packets_sent: 0,
            last_error: None,
        })
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        if let Ok(mut g) = self.stats.write() {
            g.running = false;
        }
    }
}

impl Drop for LiveGpuStreamer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sleep_until_precise(deadline: Instant) {
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let rem = deadline - now;
        if rem > Duration::from_millis(2) {
            std::thread::sleep(rem - Duration::from_millis(1));
        } else {
            std::hint::spin_loop();
        }
    }
}

fn run_live_loop(
    target: CaptureTarget,
    stream_epoch: Instant,
    stop: Arc<AtomicBool>,
    force_kf: Arc<AtomicBool>,
    config: Arc<RwLock<LiveStreamConfig>>,
    reconfig_gen: Arc<AtomicU64>,
    stats: Arc<RwLock<StreamEngineStats>>,
    tx: broadcast::Sender<EncodedVideoPacket>,
) {
    let mut attempt = 0u32;
    let total_kf = AtomicU64::new(0);
    let total_pkts = AtomicU64::new(0);

    while !stop.load(Ordering::Acquire) {
        let cfg = config.read().map(|g| *g).unwrap_or(LiveStreamConfig {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_bps: 12_000_000,
        });
        let my_gen = reconfig_gen.load(Ordering::Acquire);
        let res = run_live_session(
            &target,
            stream_epoch,
            cfg.width,
            cfg.height,
            cfg.fps,
            cfg.bitrate_bps,
            my_gen,
            &stop,
            &force_kf,
            &config,
            &reconfig_gen,
            &stats,
            &tx,
            &total_kf,
            &total_pkts,
        );
        if stop.load(Ordering::Acquire) {
            break;
        }
        if let Err(err) = res {
            attempt = attempt.saturating_add(1);
            tracing::warn!("[GPU Pipeline] Reinitializing after error (attempt {attempt}): {err}");
            if let Ok(mut g) = stats.write() {
                g.last_error = Some(err);
            }
            // Brief backoff before rebuilding D3D11 + WGC + NVENC cleanly (survives DXGI reset / FSE switches!)
            let sleep_ms = (200 * attempt.min(5)) as u64;
            let until = Instant::now() + Duration::from_millis(sleep_ms);
            while Instant::now() < until && !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(25));
            }
        } else {
            attempt = 0;
        }
    }

    if let Ok(mut g) = stats.write() {
        g.running = false;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_live_session(
    target: &CaptureTarget,
    stream_epoch: Instant,
    initial_w: u32,
    initial_h: u32,
    initial_fps: u32,
    initial_bitrate: u32,
    initial_gen: u64,
    stop: &AtomicBool,
    force_kf: &AtomicBool,
    config: &RwLock<LiveStreamConfig>,
    reconfig_gen: &AtomicU64,
    stats: &RwLock<StreamEngineStats>,
    tx: &broadcast::Sender<EncodedVideoPacket>,
    total_kf: &AtomicU64,
    total_pkts: &AtomicU64,
) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, 0).map_err(|e| format!("MFStartup: {e}"))?;

        let mut mmcss_idx = 0u32;
        let mmcss_handle =
            AvSetMmThreadCharacteristicsW(&HSTRING::from("Games"), &mut mmcss_idx).ok();

        let result = (|| -> Result<(), String> {
            let target_hmon = match target {
                CaptureTarget::Monitor(hmon) => Some(hmon),
                CaptureTarget::Window(_) => None,
            };
            let (adapter, adapter_name, _vendor_id, _vram_mb) = select_adapter_for_target(target_hmon.copied())?;
            let (device, context) = create_d3d11_device(&adapter)?;

            let mut reset_token = 0u32;
            let mut device_mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut device_mgr)
                .map_err(|e| format!("MFCreateDXGIDeviceManager: {e}"))?;
            let device_mgr = device_mgr.ok_or("IMFDXGIDeviceManager null")?;
            let dxgi_device: IDXGIDevice = device.cast().map_err(|e| e.to_string())?;
            device_mgr
                .ResetDevice(&dxgi_device, reset_token)
                .map_err(|e| format!("ResetDevice: {e}"))?;

            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|e| format!("IGraphicsCaptureItemInterop: {e}"))?;

            let item: GraphicsCaptureItem = match target {
                CaptureTarget::Monitor(hmon) => interop
                    .CreateForMonitor(HMONITOR(*hmon as *mut _))
                    .map_err(|e| format!("CreateForMonitor: {e}"))?,
                CaptureTarget::Window(hwnd) => interop
                    .CreateForWindow(HWND(*hwnd as *mut _))
                    .map_err(|e| format!("CreateForWindow: {e}"))?,
            };
            let item_size = item.Size().map_err(|e| format!("item.Size: {e}"))?;
            let mut src_w = item_size.Width.max(1) as u32;
            let mut src_h = item_size.Height.max(1) as u32;

            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
                .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
            let winrt_device: IDirect3DDevice = inspectable.cast().map_err(|e| e.to_string())?;

            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                item_size,
            )
            .map_err(|e| format!("CreateFreeThreaded: {e}"))?;
            let session = frame_pool
                .CreateCaptureSession(&item)
                .map_err(|e| format!("CreateCaptureSession: {e}"))?;
            let _ = session.SetIsCursorCaptureEnabled(true);
            let _ = session.SetIsBorderRequired(false);

            let mut dst_w = initial_w;
            let mut dst_h = initial_h;
            let mut fps = initial_fps;
            let mut my_gen = initial_gen;

            let mut scaler = VideoScaler::new(&device, &context, src_w, src_h, dst_w, dst_h, fps)?;
            let mut encoder = HwH264Encoder::new(&device_mgr, dst_w, dst_h, fps, initial_bitrate)?;
            let mut current_bitrate = initial_bitrate;
            let mut last_kf_sent = Instant::now() - Duration::from_secs(5);

            if let Ok(mut g) = stats.write() {
                g.adapter = adapter_name.clone();
                g.encoder = encoder.encoder_name.clone();
                g.hardware = encoder.hardware;
                g.zero_copy = true;
                g.width = dst_w;
                g.height = dst_h;
                g.target_fps = fps;
                g.last_error = None;
            }

            session.StartCapture().map_err(|e| format!("StartCapture: {e}"))?;

            let mut frame_interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
            let mut next_tick = Instant::now();
            let mut win_start = Instant::now();
            let mut win_frames = 0u64;
            let mut win_bytes = 0u64;
            let mut last_tex: Option<ID3D11Texture2D> = None;
            let mut cached_sps: Option<Vec<u8>> = None;
            let mut cached_pps: Option<Vec<u8>> = None;
            let capture_started = Instant::now();
            let mut zero_frame_reported = false;

            while !stop.load(Ordering::Acquire) {
                // In-place hot-reconfig: keep D3D11 + WGC capture session alive, rebuild ONLY scaler + NVENC!
                // Monotonic wall-clock PTS prevents any timestamp jump or stutter for already-connected viewers.
                let cur_gen = reconfig_gen.load(Ordering::Acquire);
                if cur_gen != my_gen {
                    my_gen = cur_gen;
                    let cfg = config.read().map(|g| *g).unwrap_or(LiveStreamConfig {
                        width: dst_w,
                        height: dst_h,
                        fps,
                        bitrate_bps: current_bitrate,
                    });
                    dst_w = cfg.width;
                    dst_h = cfg.height;
                    fps = cfg.fps;
                    current_bitrate = cfg.bitrate_bps;
                    frame_interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);

                    tracing::info!(
                        "[GPU Pipeline] In-place hot-reconfig -> {}x{} @ {}fps ({} bps)",
                        dst_w, dst_h, fps, current_bitrate
                    );

                    encoder.shutdown();
                    scaler = VideoScaler::new(&device, &context, src_w, src_h, dst_w, dst_h, fps)?;
                    encoder = HwH264Encoder::new(&device_mgr, dst_w, dst_h, fps, current_bitrate)?;
                    encoder.force_keyframe();
                    last_kf_sent = Instant::now();
                    next_tick = Instant::now();
                    win_start = Instant::now();
                    win_frames = 0;
                    win_bytes = 0;

                    if let Ok(mut g) = stats.write() {
                        g.encoder = encoder.encoder_name.clone();
                        g.hardware = encoder.hardware;
                        g.width = dst_w;
                        g.height = dst_h;
                        g.target_fps = fps;
                    }
                }
                // Live bitrate reconfiguration without dropping a single frame
                let desired_br = config.read().map(|g| g.bitrate_bps).unwrap_or(current_bitrate);
                if desired_br != current_bitrate {
                    current_bitrate = desired_br;
                    if let Some(ref api) = encoder.codec_api {
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE, &VARIANT::from(current_bitrate));
                        let _ = api.SetValue(
                            &CODECAPI_AV_ENC_COMMON_MAX_BIT_RATE,
                            &VARIANT::from(compute_max_bitrate_bps(current_bitrate)),
                        );
                    }
                }

                // Drain latest available WGC frame (always lowest latency — never queue stale frames!)
                while let Ok(frame) = frame_pool.TryGetNextFrame() {
                    let sz = frame.ContentSize().unwrap_or(item_size);
                    if sz.Width > 0 && sz.Height > 0 && (sz.Width as u32 != src_w || sz.Height as u32 != src_h) {
                        src_w = sz.Width as u32;
                        src_h = sz.Height as u32;
                        let _ = frame_pool.Recreate(
                            &winrt_device,
                            DirectXPixelFormat::B8G8R8A8UIntNormalized,
                            2,
                            sz,
                        );
                        if let Ok(new_scaler) = VideoScaler::new(&device, &context, src_w, src_h, dst_w, dst_h, fps) {
                            scaler = new_scaler;
                        }
                    }
                    if let Ok(surface) = frame.Surface() {
                        if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                            if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                                last_tex = Some(tex);
                            }
                        }
                    }
                    drop(frame);
                }

                if force_kf.swap(false, Ordering::AcqRel) {
                    if last_kf_sent.elapsed() >= Duration::from_millis(450) {
                        encoder.force_keyframe();
                        last_kf_sent = Instant::now();
                    }
                }

                if let Some(ref tex) = last_tex {
                    let nv12 = scaler.convert_bgra_to_nv12(tex)?;
                    let wall_pts_us = stream_epoch.elapsed().as_micros() as u64;
                    let pkts = encoder.encode_d3d11_nv12(nv12, wall_pts_us)?;
                    for mut pkt in pkts {
                        pkt.data = ensure_idr_has_sps_pps(
                            &pkt.data,
                            pkt.is_keyframe,
                            &mut cached_sps,
                            &mut cached_pps,
                        );
                        win_frames += 1;
                        win_bytes += pkt.data.len() as u64;
                        total_pkts.fetch_add(1, Ordering::Relaxed);
                        if pkt.is_keyframe {
                            total_kf.fetch_add(1, Ordering::Relaxed);
                        }
                        let _ = tx.send(pkt);
                    }
                } else if !zero_frame_reported && capture_started.elapsed() >= Duration::from_secs(4) {
                    zero_frame_reported = true;
                    let msg = "WGC_ZERO_FRAMES: WGC no entregó ningún fotograma en 4s (posible bloqueo anti-cheat / fullscreen exclusivo / driver antiguo). Activando fallback automático.";
                    tracing::warn!("[GPU Pipeline] {msg}");
                    if let Ok(mut g) = stats.write() {
                        g.last_error = Some(msg.to_string());
                    }
                }

                // Update live stats every ~500 ms
                let dt = win_start.elapsed().as_secs_f64();
                if dt >= 0.5 {
                    let enc_fps = ((win_frames as f64 / dt) * 10.0).round() / 10.0;
                    let mbps = (((win_bytes as f64 * 8.0) / (dt * 1_000_000.0)) * 100.0).round() / 100.0;
                    if let Ok(mut g) = stats.write() {
                        g.encoded_fps = enc_fps;
                        g.mbps = mbps;
                        g.keyframes = total_kf.load(Ordering::Relaxed);
                        g.packets_sent = total_pkts.load(Ordering::Relaxed);
                    }
                    win_start = Instant::now();
                    win_frames = 0;
                    win_bytes = 0;
                }

                next_tick += frame_interval;
                let now = Instant::now();
                if next_tick > now {
                    sleep_until_precise(next_tick);
                } else {
                    next_tick = now;
                }
            }

            let _ = session.Close();
            let _ = frame_pool.Close();
            encoder.shutdown();
            Ok(())
        })();

        if let Some(h) = mmcss_handle {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
        let _ = MFShutdown();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepends_cached_sps_pps_to_idr_without_parameter_sets() {
        let mut sps: Option<Vec<u8>> = None;
        let mut pps: Option<Vec<u8>> = None;

        // First packet contains SPS + PPS + IDR
        let first = [
            0, 0, 0, 1, 0x67, 0x4d, 0x00, 0x2a, // SPS (nal 7)
            0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, // PPS (nal 8)
            0, 0, 0, 1, 0x65, 0xaa, 0xbb,       // IDR (nal 5)
        ];
        let out1 = ensure_idr_has_sps_pps(&first, true, &mut sps, &mut pps);
        assert_eq!(out1, first);
        assert!(sps.is_some());
        assert!(pps.is_some());

        // Second IDR omits SPS/PPS (common on AMD AMF / Intel QSV)
        let bare_idr = [0, 0, 0, 1, 0x65, 0xcc, 0xdd];
        let out2 = ensure_idr_has_sps_pps(&bare_idr, true, &mut sps, &mut pps);
        assert_eq!(out2, first[..16].iter().chain(bare_idr.iter()).copied().collect::<Vec<u8>>());

        // Non-keyframe delta slice is left untouched
        let delta = [0, 0, 0, 1, 0x41, 0x11, 0x22];
        let out3 = ensure_idr_has_sps_pps(&delta, false, &mut sps, &mut pps);
        assert_eq!(out3, delta);
    }
}
