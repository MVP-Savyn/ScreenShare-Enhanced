pub mod audio;
pub mod gpu_pipeline;
pub mod sources;

use crate::types::SystemCapabilities;

#[repr(C)]
struct Osversioninfoexw {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
    w_service_pack_major: u16,
    w_service_pack_minor: u16,
    w_suite_mask: u16,
    w_product_type: u8,
    w_reserved: u8,
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(lp_version_information: *mut Osversioninfoexw) -> i32;
}

/// Returns the true Windows build number (never lied to by compatibility shims).
pub fn windows_build_number() -> u32 {
    unsafe {
        let mut info: Osversioninfoexw = std::mem::zeroed();
        info.dw_os_version_info_size = std::mem::size_of::<Osversioninfoexw>() as u32;
        if RtlGetVersion(&mut info) == 0 {
            info.dw_build_number
        } else {
            0
        }
    }
}

/// `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS` requires Windows 10 build 20348+ (Server 2022 / Windows 11).
pub fn supports_process_loopback() -> bool {
    windows_build_number() >= 20348
}

pub fn capabilities(
    cloudflared_installed: bool,
    cloudflared_path: Option<String>,
    lan_ip: Option<String>,
) -> SystemCapabilities {
    let build = windows_build_number();
    let displays = sources::list_monitors().len();
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    SystemCapabilities {
        os: "windows".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        os_build: build,
        process_loopback_supported: build >= 20348,
        cpu_cores,
        displays,
        cloudflared_installed,
        cloudflared_path,
        capture_chain: vec![
            "WGC (Windows.Graphics.Capture, D3D11 — Fase 3)".to_string(),
            "DXGI Desktop Duplication (fallback GPUs antiguas)".to_string(),
            "Electron desktopCapturer HW (activo en v1)".to_string(),
            "GDI BitBlt (último recurso VMs/RDP)".to_string(),
        ],
        encoder_chain: vec![
            "AV1 HW (NVENC / AMF / QSV)".to_string(),
            "HEVC HW (NVENC / AMF / QSV)".to_string(),
            "H.264 HW (mínimo común garantizado)".to_string(),
            "Software H.264 (OpenH264 / fallback automático)".to_string(),
        ],
        lan_ip,
    }
}
