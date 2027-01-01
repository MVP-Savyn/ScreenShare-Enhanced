<div align="center">

# ScreenShare Enhanced

**Compartir pantalla P2P nativo por GPU para Discord (Vencord / Equicord / CinemaCord)**

[![Release](https://img.shields.io/github/v/release/MVP-Savyn/ScreenShare-Enhanced?color=f5c542&label=Release)](https://github.com/MVP-Savyn/ScreenShare-Enhanced/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux%20(Wayland%2FHyprland)-0ea5e9)](#instalación)
[![Rust](https://img.shields.io/badge/Engine-Rust%20%2B%20str0m%20%2B%20NVENC-f97316)](#arquitectura)
[![Discord APIs](https://img.shields.io/badge/Discord%20Streaming%20APIs-0%25%20used-22c55e)](#seguridad-y-privacidad)

[🌐 Página Web](https://mvp-savyn.github.io/ScreenShare-Enhanced/) · [📚 Documentación](https://mvp-savyn.github.io/ScreenShare-Enhanced/docs.html) · [⬇ Descargar v1.0.0](https://github.com/MVP-Savyn/ScreenShare-Enhanced/releases/latest)

</div>

---

> **No utiliza las APIs ni los servidores de streaming de Discord.** Funciona íntegramente con su propia tecnología: captura GPU *zero-copy* en Rust (`WGC` → `ID3D11VideoProcessor` BT.709 → `NVENC` / `AMF` / `QSV`), motor **WebRTC P2P en Rust puro (`str0m`)**, **malla P2P entre espectadores sin límite** y respaldo automático **Relay HTTPS WebCodecs** sobre Cloudflare Quick Tunnel (`$0`, cero configuración).

---

## Características (v1.0.0)

- **Vista previa del host en vivo y sin lag:** decodificada por hardware con `WebCodecs VideoDecoder` desde `/api/stream/preview-ws` y pausada automáticamente cuando Discord pierde el foco (**0% CPU**).
- **Multiplataforma (Windows / macOS / Linux Wayland & Hyprland):**
  - **Windows x64:** captura GPU *zero-copy* (`WGC + D3D11 + NVENC/AMF/QSV`) y `str0m` WebRTC nativo.
  - **macOS Universal (arm64 + x86_64):** `ScreenCaptureKit` / `VideoToolbox` + `system_profiler` Hz + `str0m` (`apple-crypto`).
  - **Linux x64 (Wayland / Hyprland / X11):** `hyprctl` para monitores/Hz/ventanas reales + `PipeWire` / `xdg-desktop-portal-hyprland` + `str0m` (`rust-crypto`).
- **Malla P2P Swarm auto-reparable (sin límite de espectadores):** los primeros **6** espectadores se conectan directo a la GPU del host (`str0m`); los siguientes se enlazan P2P a otros espectadores listos (hasta **3 hijos por par**), manteniendo acotada la subida del host. Si un padre se desconecta, sus hijos se reubican automáticamente (`swarm-parent-left` → `swarm-reattach`).
- **P2P-first + Relay HTTPS WebCodecs:** siempre prioriza UDP directo (`str0m` DTLS-SRTP). Si un invitado está detrás de CGNAT estricto o VPN que bloquea UDP, puede cambiar a **Relay HTTPS** (o entra automáticamente si ICE falla), decodificando en GPU con `WebCodecs VideoDecoder`.
- **Interfaz Discord dorada + PiP instantáneo:**
  - Botón dorado clon con destellitos en hover y modal translúcido obsidian.
  - Ventana flotante instantánea con spinner dorado mientras el túnel verifica DNS por DoH (`1.1.1.1/dns-query`).
  - HUD minimalista: resolución y FPS abajo a la izquierda, aviso amarillo centrado si hay fallback/límite y **icono de ojo + contador** con lista de espectadores (incluyendo etiquetas `(Swarm)` y `(Relay)`).
  - Rich Presence con enlace a la llamada (sin exponer el token secreto).
- **Audio aislado WASAPI loopback (Rust):** captura por proceso en ventana/juego o excluye Discord en pantalla completa para cero eco.
- **Opt-in e integración limpia con CinemaCord:** arranca desactivado por defecto (`defaultEnabled: false`) y solo lanza el daemon cuando el usuario comparte pantalla.

---

## Arquitectura

```text
Pantalla / Ventana
  └─▶ WGC (Windows Graphics Capture)
        └─▶ ID3D11VideoProcessor (BT.709 Full -> Studio 16–235)
              └─▶ HW H.264 MFT (NVENC / AMF / QSV)
                    ├─▶ str0m WebRTC P2P (primeros 6 viewers, DTLS-SRTP E2E)
                    │     └─▶ Swarm P2P Tree (viewer -> hasta 3 viewers, sin límite)
                    └─▶ Fallback WSS/HTTPS Binary H.264 -> WebCodecs VideoDecoder
```

---

## Seguridad y Privacidad

| Aspecto | P2P Directo / Swarm | Relay HTTPS (WebCodecs) |
| :--- | :--- | :--- |
| **Cifrado** | DTLS-SRTP E2E | TLS/WSS (terminado en Cloudflare) |
| **IP pública visible** | Sí (estándar WebRTC) | No (oculta tras Cloudflare) |
| **Tokens de sala** | 128-bit (viewer) / 192-bit (host), comparación en tiempo constante | Igual |
| **Control API local** | Solo `127.0.0.1`, header obligatorio, sin CORS permisivo | Igual |
| **Anti-DoS `/ws`** | 20 joins / 10s (`429`) y tope de 100 peers/sala (`503`) | Igual |

---

## Instalación

- **Windows 10/11 (x64):** descarga `ScreenShareEnhanced-win-x64.zip` desde [Releases](https://github.com/MVP-Savyn/ScreenShare-Enhanced/releases/latest) y extráelo en `%LOCALAPPDATA%\ScreenShareEnhanced\addon-dist\`.
- **macOS Universal (arm64 + x86_64) y Linux x64 (Wayland / Hyprland / X11):**
  ```bash
  curl -fsSL https://mvp-savyn.github.io/ScreenShare-Enhanced/install.sh | bash
  ```
  - En **Hyprland**: instala `pipewire`, `wireplumber` y `xdg-desktop-portal-hyprland`, y lanza Discord con `--enable-features=WebRTCPipeWireCapturer`.
  - En **macOS**: concede permiso de *Grabación de pantalla* en *Ajustes del Sistema → Privacidad y seguridad*.
- Encadena `chain-loader.js` con tu instalación de **Vencord**, **Equicord** o **CinemaCord** y activa **ScreenShareEnhanced** en *Ajustes → Plugins*.

---

## Compilar y probar desde fuente

```powershell
npm install
npm run typecheck
cargo test --manifest-path daemon/Cargo.toml
cargo build --release --manifest-path daemon/Cargo.toml
npm run build:addon
```

El bundle generado queda en `release-out/addon-dist/`.

---

## Enlaces

- Web oficial: https://mvp-savyn.github.io/ScreenShare-Enhanced/
- Documentación técnica: https://mvp-savyn.github.io/ScreenShare-Enhanced/docs.html
- Repositorio: https://github.com/MVP-Savyn/ScreenShare-Enhanced

---

## Nota de desarrollo

Este proyecto ha sido desarrollado mediante *vibecoding* asistido por IA ([Google Antigravity](https://antigravity.google/)), aplicando conocimientos informáticos y criterio técnico para cuidar el pipeline GPU, la seguridad y el buen rendimiento con bajo consumo de recursos.
