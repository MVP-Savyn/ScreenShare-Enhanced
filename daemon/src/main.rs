mod audio_opus;
mod backend;
mod iroh_transport;
mod media_rtc;
mod net_nat;
mod platform;
mod process_guard;
mod server;
mod signaling;
mod tunnel;
mod turn_client;
mod types;
mod utils;
mod watch_html;

use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use crate::audio_opus::OpusBroadcaster;
use crate::iroh_transport::IrohManager;
use crate::media_rtc::MediaRtcHub;
use crate::platform::AudioManager;
use crate::process_guard::{spawn_parent_watchdog, ProcessGuard};
use crate::server::{build_control_router, build_public_router, AppState};
use crate::signaling::SignalingHub;
use crate::tunnel::TunnelManager;
use crate::utils::generate_token;

struct CliArgs {
    media_port: u16,
    control_port: u16,
    parent_pid: Option<u32>,
    probe_gpu: bool,
    probe_fps: u32,
    probe_secs: u64,
}

fn parse_args() -> CliArgs {
    let mut args = std::env::args().skip(1);
    let mut media_port = 0u16;
    let mut control_port = 0u16;
    let mut parent_pid = None;
    let mut probe_gpu = false;
    let mut probe_fps = 60u32;
    let mut probe_secs = 3u64;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => {
                if let Some(v) = args.next() {
                    media_port = v.parse().unwrap_or(0);
                }
            }
            "--control-port" => {
                if let Some(v) = args.next() {
                    control_port = v.parse().unwrap_or(0);
                }
            }
            "--parent-pid" => {
                if let Some(v) = args.next() {
                    parent_pid = v.parse().ok();
                }
            }
            "--probe-gpu" => {
                probe_gpu = true;
            }
            "--probe-fps" => {
                if let Some(v) = args.next() {
                    probe_fps = v.parse().unwrap_or(60);
                }
            }
            "--probe-secs" => {
                if let Some(v) = args.next() {
                    probe_secs = v.parse().unwrap_or(3);
                }
            }
            _ => {}
        }
    }

    CliArgs {
        media_port,
        control_port,
        parent_pid,
        probe_gpu,
        probe_fps,
        probe_secs,
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = parse_args();

    if cli.probe_gpu {
        #[cfg(windows)]
        {
            let caps = platform::windows::gpu_pipeline::probe_gpu_capabilities();
            let bench = platform::windows::gpu_pipeline::run_gpu_probe(
                cli.probe_secs,
                1920,
                1080,
                cli.probe_fps,
                12_000_000,
            );
            println!(
                "{}",
                serde_json::json!({
                    "capabilities": caps.ok(),
                    "benchmark": match bench {
                        Ok(v) => v,
                        Err(e) => serde_json::json!({ "error": e }),
                    }
                })
            );
            return;
        }
        #[cfg(not(windows))]
        {
            println!("{}", serde_json::json!({ "error": "GPU probe only supported on Windows" }));
            return;
        }
    }

    // Read ephemeral 256-bit token from env var (never CLI args) and clear immediately
    let auth_token = std::env::var("SCREENSHARE_DAEMON_TOKEN")
        .ok()
        .filter(|s| s.len() >= 16)
        .unwrap_or_else(|| generate_token(32));
    std::env::remove_var("SCREENSHARE_DAEMON_TOKEN");

    let shutdown = CancellationToken::new();
    spawn_parent_watchdog(cli.parent_pid, shutdown.clone());

    let guard = Arc::new(ProcessGuard::new());
    let hub = Arc::new(SignalingHub::new());
    let audio = Arc::new(AudioManager::new());
    let opus = Arc::new(OpusBroadcaster::new());
    let tunnel = Arc::new(TunnelManager::new(guard.clone()));
    let media_rtc = Arc::new(MediaRtcHub::new(opus.clone()));
    let iroh = Arc::new(IrohManager::new(shutdown.clone()));

    let pub_listener = match TcpListener::bind(("0.0.0.0", cli.media_port)).await {
        Ok(l) => l,
        Err(e) => {
            error!("Failed to bind signaling port {}: {}", cli.media_port, e);
            std::process::exit(1);
        }
    };
    let ctrl_listener = match TcpListener::bind(("127.0.0.1", cli.control_port)).await {
        Ok(l) => l,
        Err(e) => {
            error!("Failed to bind private control port {}: {}", cli.control_port, e);
            std::process::exit(1);
        }
    };

    let actual_media_port = pub_listener.local_addr().unwrap().port();
    let actual_control_port = ctrl_listener.local_addr().unwrap().port();

    let state = AppState {
        media_port: actual_media_port,
        auth_token,
        hub: hub.clone(),
        audio: audio.clone(),
        opus: opus.clone(),
        tunnel: tunnel.clone(),
        media_rtc: media_rtc.clone(),
        iroh: iroh.clone(),
    };

    let pub_app = build_public_router(state.clone());
    let ctrl_app = build_control_router(state.clone());

    // Single-line JSON readiness handshake on stdout for Electron parent
    println!(
        "{}",
        serde_json::json!({
            "ready": true,
            "mediaPort": actual_media_port,
            "controlPort": actual_control_port,
            "version": env!("CARGO_PKG_VERSION")
        })
    );

    let sig_token = shutdown.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        sig_token.cancel();
    });

    let c1 = shutdown.clone();
    let c2 = shutdown.clone();
    let pub_srv = axum::serve(
        pub_listener,
        pub_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        c1.cancelled().await;
    });
    let ctrl_srv = axum::serve(ctrl_listener, ctrl_app).with_graceful_shutdown(async move {
        c2.cancelled().await;
    });

    let _ = tokio::join!(pub_srv, ctrl_srv);

    info!("Shutting down screenshare-daemon cleanly...");
    iroh.shutdown().await;
    media_rtc.stop_streamer().await;
    hub.close_all("El sidecar de ScreenShare Enhanced se ha cerrado.");
    opus.stop();
    audio.stop();
    tunnel.stop().await;
    drop(guard);
}
