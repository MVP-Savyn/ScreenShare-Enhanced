#!/usr/bin/env bash
set -euo pipefail

REPO="MVP-Savyn/ScreenShare-Enhanced"
OS="$(uname -s)"
CLIENT=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --client)
      CLIENT="${2:-}"
      shift 2
      ;;
    --vencord)
      CLIENT="vencord"
      shift
      ;;
    --equicord)
      CLIENT="equicord"
      shift
      ;;
    --none|--addon-only)
      CLIENT="none"
      shift
      ;;
    *)
      shift
      ;;
  esac
done

case "$OS" in
  Darwin)
    INSTALL_DIR="$HOME/Library/Application Support/ScreenShareEnhanced/addon-dist"
    ASSET="ScreenShareEnhanced-macos-universal.zip"
    CONFIG_BASE="$HOME/Library/Application Support"
    ;;
  Linux)
    DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
    INSTALL_DIR="$DATA_HOME/ScreenShareEnhanced/addon-dist"
    ASSET="ScreenShareEnhanced-linux-x64.tar.gz"
    CONFIG_BASE="${XDG_CONFIG_HOME:-$HOME/.config}"
    ;;
  *)
    echo "Sistema no soportado por install.sh: $OS (usa el paquete Windows x64)." >&2
    exit 1
    ;;
esac

# Detect existing client mods so we never silently force Equicord!
HAS_VENCORD=0
HAS_EQUICORD=0
[[ -d "$CONFIG_BASE/Vencord" ]] && HAS_VENCORD=1
[[ -d "$CONFIG_BASE/Equicord" ]] && HAS_EQUICORD=1

if [[ -z "$CLIENT" ]]; then
  echo ""
  echo "ScreenShare Enhanced — Instalador ($OS)"
  echo "----------------------------------------"
  if [[ "$HAS_VENCORD" -eq 1 && "$HAS_EQUICORD" -eq 0 ]]; then
    echo "Detectado: Vencord instalado."
  elif [[ "$HAS_EQUICORD" -eq 1 && "$HAS_VENCORD" -eq 0 ]]; then
    echo "Detectado: Equicord instalado."
  elif [[ "$HAS_VENCORD" -eq 1 && "$HAS_EQUICORD" -eq 1 ]]; then
    echo "Detectados: Vencord y Equicord instalados."
  else
    echo "No se detectó Vencord ni Equicord todavía."
  fi
  echo ""
  echo "¿Con qué cliente quieres usar ScreenShare Enhanced?"
  echo "  1) Vencord"
  echo "  2) Equicord"
  echo "  3) Solo instalar el módulo (ya tengo Vencord / Equicord / SuperCord)"
  echo ""
  if [[ -r /dev/tty ]]; then
    printf "Elige una opción [1/2/3]: " > /dev/tty
    read -r choice < /dev/tty || choice="3"
  else
    choice="3"
  fi
  case "$choice" in
    1) CLIENT="vencord" ;;
    2) CLIENT="equicord" ;;
    *) CLIENT="none" ;;
  esac
fi

URL="https://github.com/$REPO/releases/latest/download/$ASSET"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo ""
echo "Descargando $ASSET..."
curl -fL "$URL" -o "$TMP/$ASSET"

mkdir -p "$INSTALL_DIR"
if [[ "$ASSET" == *.zip ]]; then
  unzip -o "$TMP/$ASSET" -d "$INSTALL_DIR" >/dev/null
else
  tar -xzf "$TMP/$ASSET" -C "$INSTALL_DIR"
fi

chmod +x "$INSTALL_DIR/bin/screenshare-daemon" 2>/dev/null || true

if [[ "$CLIENT" == "vencord" && "$HAS_VENCORD" -eq 0 ]]; then
  echo ""
  echo "Abriendo instalador oficial de Vencord..."
  sh -c "$(curl -sS https://raw.githubusercontent.com/Vendicated/VencordInstaller/main/install.sh)" || true
elif [[ "$CLIENT" == "equicord" && "$HAS_EQUICORD" -eq 0 ]]; then
  echo ""
  echo "Abriendo instalador oficial de Equicord..."
  sh -c "$(curl -sS https://raw.githubusercontent.com/Equicord/Equilotl/main/install.sh)" || true
fi

echo ""
echo "ScreenShare Enhanced instalado en:"
echo "  $INSTALL_DIR"
echo "Cliente seleccionado: $CLIENT"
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
echo "Siguiente paso: encadena $INSTALL_DIR/chain-loader.js en tu cliente ($CLIENT)"
echo "y activa 'ScreenShareEnhanced' en Ajustes -> Plugins."
