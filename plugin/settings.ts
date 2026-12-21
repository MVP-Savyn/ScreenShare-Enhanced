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
        default: true
    },
    enableRichPresence: {
        type: OptionType.BOOLEAN,
        description: "Mostrar actividad Rich Presence con botón para unirse a la llamada (protege el enlace para quienes estén dentro)",
        default: true
    },
    uploadBudgetMbps: {
        type: OptionType.SELECT,
        description: "Presupuesto máximo de subida para directos (limita cuántos espectadores tiran del host antes de pasar al árbol Swarm)",
        options: [
            { label: "Auto (según límite directo)", value: "0", default: true },
            { label: "10 Mbps (ADSL / fibra justa)", value: "10" },
            { label: "25 Mbps (línea doméstica típica)", value: "25" },
            { label: "50 Mbps (fibra simétrica media)", value: "50" },
            { label: "100 Mbps (fibra alta)", value: "100" }
        ]
    },
    maxDirectViewers: {
        type: OptionType.SELECT,
        description: "Máximo de espectadores directos al host antes de derivar al Swarm P2P entre espectadores",
        options: [
            { label: "2 directos (mínima carga de subida)", value: "2" },
            { label: "3 directos (Recomendado)", value: "3", default: true },
            { label: "4 directos", value: "4" },
            { label: "6 directos (solo fibra alta)", value: "6" }
        ]
    },
    maxRelayViewers: {
        type: OptionType.SELECT,
        description: "Máximo de espectadores simultáneos por Relay HTTPS/WSS (usa Opus 128 kbps; evita saturar el túnel gratuito)",
        options: [
            { label: "0 (solo P2P / Swarm / TURN)", value: "0" },
            { label: "1 espectador en Relay", value: "1" },
            { label: "2 espectadores en Relay (Recomendado)", value: "2", default: true },
            { label: "4 espectadores en Relay", value: "4" }
        ]
    },
    customSignalingUrl: {
        type: OptionType.STRING,
        description: "Opcional (Avanzado): URL WebSocket de señalización propia (ej. wss://signal.tudominio.com/ws). Vacío = servidor integrado gratis",
        default: ""
    },
    customWatchBaseUrl: {
        type: OptionType.STRING,
        description: "Opcional (Avanzado): URL base pública propia para los enlaces /watch (ej. https://stream.tudominio.com). Vacío = túnel Cloudflare gratis",
        default: ""
    },
    customTurnUrl: {
        type: OptionType.STRING,
        description: "Opcional (Avanzado): servidor TURN UDP propio (ej. turn:tu-vps.com:3478) para NAT simétrico o privacidad de IP (solo UDP, sin TCP/TLS)",
        default: ""
    },
    customTurnUser: {
        type: OptionType.STRING,
        description: "Opcional: usuario TURN estático (si no usas REST secret)",
        default: ""
    },
    customTurnPass: {
        type: OptionType.STRING,
        description: "Opcional: contraseña TURN estática (se comparte con los espectadores de la sala; mejor usar REST secret con coturn)",
        default: ""
    },
    turnRestSecret: {
        type: OptionType.STRING,
        description: "Opcional (Recomendado con coturn): static-auth-secret para generar credenciales temporales HMAC-SHA1 (el secreto nunca sale de tu PC)",
        default: ""
    },
    forceTurnRelay: {
        type: OptionType.BOOLEAN,
        description: "Opcional: forzar modo solo TURN relay (oculta tu IP real a los espectadores; requiere TURN configurado)",
        default: false
    },
    customSfuUrl: {
        type: OptionType.STRING,
        description: "Opcional (Audiencias grandes 10–100+): URL de tu servidor SFU / LiveKit propio (ver carpeta selfhost/ del repositorio)",
        default: ""
    },
    clipsEnabled: {
        type: OptionType.BOOLEAN,
        description: "Activar caché de clips instantáneos al ver transmisiones (desactivado por defecto; solo gasta memoria si lo activas)",
        default: false
    },
    clipDurationSec: {
        type: OptionType.SELECT,
        description: "Duración de los clips instantáneos guardados",
        options: [
            { label: "Últimos 30 segundos", value: "30" },
            { label: "Último minuto (Recomendado)", value: "60", default: true },
            { label: "Últimos 2 minutos", value: "120" }
        ]
    },
    clipRamLimitMb: {
        type: OptionType.SELECT,
        description: "Límite de caché en RAM antes de volcar al disco (ej. 1440p 80fps)",
        options: [
            { label: "150 MB RAM", value: "150" },
            { label: "300 MB RAM (Recomendado)", value: "300", default: true },
            { label: "500 MB RAM", value: "500" }
        ]
    },
    clipDiskSpill: {
        type: OptionType.BOOLEAN,
        description: "Volcar caché antigua al disco automáticamente al superar el límite de RAM (con colchón adaptativo en RAM si el disco es lento)",
        default: true
    }
});
