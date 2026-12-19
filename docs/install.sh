#!/usr/bin/env bash
set -euo pipefail

REPO="MVP-Savyn/ScreenShare-Enhanced"
OS="$(uname -s)"

case "$OS" in
  Darwin)
    INSTALL_DIR="$HOME/Library/Application Support/ScreenShareEnhanced/addon-dist"
    ASSET="ScreenShareEnhanced-macos-universal.zip"
    ;;
  Linux)
    DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
    INSTALL_DIR="$DATA_HOME/ScreenShareEnhanced/addon-dist"
    ASSET="ScreenShareEnhanced-linux-x64.tar.gz"
    ;;
  *)
    echo "Sistema no soportado por install.sh: $OS (usa el paquete Windows x64)." >&2
    exit 1
    ;;
esac

URL="https://github.com/$REPO/releases/latest/download/$ASSET"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Descargando $ASSET..."
curl -fL "$URL" -o "$TMP/$ASSET"

mkdir -p "$INSTALL_DIR"
if [[ "$ASSET" == *.zip ]]; then
  unzip -o "$TMP/$ASSET" -d "$INSTALL_DIR" >/dev/null
else
  tar -xzf "$TMP/$ASSET" -C "$INSTALL_DIR"
fi

chmod +x "$INSTALL_DIR/bin/screenshare-daemon" 2>/dev/null || true

echo ""
echo "ScreenShare Enhanced instalado en:"
echo "  $INSTALL_DIR"
echo ""
if [[ "$OS" == "Linux" ]]; then
  if [[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]]; then
    echo "Detectado Hyprland (Wayland). Asegúrate de tener:"
    echo "  - pipewire + wireplumber"
    echo "  - xdg-desktop-portal-hyprland"
    echo "  - Flag Electron recomendado: --enable-features=WebRTCPipeWireCapturer"
  elif [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
    echo "Detectado Wayland. Asegúrate de tener pipewire + xdg-desktop-portal activos."
  fi
elif [[ "$OS" == "Darwin" ]]; then
  echo "En macOS recuerda conceder permiso de 'Grabación de pantalla' a Discord"
  echo "en Ajustes del Sistema -> Privacidad y seguridad -> Grabación de pantalla."
fi
echo ""
echo "Siguiente paso: encadena $INSTALL_DIR/chain-loader.js con Vencord / Equicord / CinemaCord"
echo "y activa 'ScreenShareEnhanced' en Ajustes -> Plugins."
