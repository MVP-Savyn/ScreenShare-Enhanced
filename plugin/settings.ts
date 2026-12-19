import { definePluginSettings } from "@api/Settings";
import { OptionType } from "@utils/types";

export const settings = definePluginSettings({
    defaultProfile: {
        type: OptionType.SELECT,
        description: "Perfil de calidad por defecto al compartir pantalla",
        options: [
            { label: "Automático (1080p60 • 10 Mbps)", value: "auto", default: true },
            { label: "Juego (1080p60 • 16 Mbps • Fluidez)", value: "game" },
            { label: "Texto / Código (1440p30 • Bordes nítidos)", value: "text" },
            { label: "Cine / Vídeo (1080p60 • Audio 256 kbps)", value: "cinema" },
            { label: "Ahorro / Móvil (720p30 • 3 Mbps)", value: "saver" }
        ]
    },
    autoTunnel: {
        type: OptionType.BOOLEAN,
        description: "Crear túnel de señalización Cloudflare gratis automáticamente (0 config, el vídeo siempre va P2P directo)",
        default: true
    },
    excludeDiscordAudio: {
        type: OptionType.BOOLEAN,
        description: "Excluir el audio de Discord al compartir pantalla completa (WASAPI per-process loopback, cero eco)",
        default: true
    },
    showStatsHud: {
        type: OptionType.BOOLEAN,
        description: "Mostrar HUD discreto con códec, FPS, Mbps, RTT y estado P2P/TURN",
        default: true
    },
    postInviteToChat: {
        type: OptionType.BOOLEAN,
        description: "Enviar automáticamente el enlace de visualización P2P en el canal actual al iniciar",
        default: false
    },
    enableRichPresence: {
        type: OptionType.BOOLEAN,
        description: "Mostrar actividad Rich Presence con botón para unirse a la llamada (protege el enlace para quienes estén dentro)",
        default: true
    },
    customSignalingUrl: {
        type: OptionType.STRING,
        description: "Opcional: URL WebSocket de señalización propia (ej. wss://signal.tudominio.com/ws). Vacío = servidor integrado gratis",
        default: ""
    },
    customTurnUrl: {
        type: OptionType.STRING,
        description: "Opcional: servidor TURN para NAT simétrico estricto o privacidad de IP (ej. turn:host:3478)",
        default: ""
    },
    customTurnUser: {
        type: OptionType.STRING,
        description: "Opcional: usuario TURN",
        default: ""
    },
    customTurnPass: {
        type: OptionType.STRING,
        description: "Opcional: credencial/contraseña TURN",
        default: ""
    }
});
