import { copyWithToast, getCurrentChannel, sendMessage } from "@utils/discord";
import definePlugin from "@utils/types";
import { showToast, UserStore } from "@webpack/common";
import { settings } from "./settings.ts";
import "./styles.css";
import type { AudioTarget, NativeCaptureSource, RoomInfo, RoutingSummary, ShareProfile, StreamStats } from "./types.ts";
import { ScreenShareHostSession } from "./webrtc/peerHost.ts";
import { createWasapiAudioTrack, type WasapiTrackHandle } from "./webrtc/wasapiAudio.ts";

const getNative = () => window.VencordNative?.pluginHelpers?.ScreenShareEnhanced;
const getRestAPI = () => (window as any).Vencord?.Webpack?.Common?.RestAPI;

// Crisp even-odd SVG: rounded monitor + stand with curved share arrow cleanly CUT OUT in the middle
const SHARE_MONITOR_CUTOUT_SVG = `<svg viewBox="0 0 24 24" width="22" height="22" fill="none" aria-hidden="true">
  <path fill="currentColor" fill-rule="evenodd" clip-rule="evenodd"
    d="M4 3C2.895 3 2 3.895 2 5v10c0 1.105.895 2 2 2h6.8v1.8H8a1 1 0 1 0 0 2h8a1 1 0 1 0 0-2h-2.8V17H20c1.105 0 2-.895 2-2V5c0-1.105-.895-2-2-2H4Zm8.55 3.65a.65.65 0 0 1 1.1-.46l3.05 3.05a.65.65 0 0 1 0 .92l-3.05 3.05a.65.65 0 0 1-1.1-.46v-1.48c-2.3.14-3.85.94-4.95 2.48-.12.16-.38.07-.37-.14.12-3.02 2.02-5.1 5.32-5.48V6.65Z"/>
</svg>`;

const APPS_ICON_SVG = `<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><path d="M4 5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5Zm2 2v8h12V7H6Z"/><path d="M2 18.5a1 1 0 0 1 1-1h18a1 1 0 1 1 0 2H3a1 1 0 0 1-1-1Z"/></svg>`;
const MONITOR_ICON_SVG = `<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><path d="M4 3a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h7v2H8a1 1 0 1 0 0 2h8a1 1 0 1 0 0-2h-3v-2h7a2 2 0 0 0 2-2V5a2 2 0 0 0-2-2H4Z"/></svg>`;
const CAMERA_ICON_SVG = `<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><path d="M4 6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-1.5l4.4 2.75A1 1 0 0 0 22 16.4V7.6a1 1 0 0 0-1.6-.85L16 9.5V8a2 2 0 0 0-2-2H4Z"/></svg>`;
const GEAR_ICON_SVG = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3.2"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/></svg>`;
const STOP_SCREEN_SVG = `<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor"><path d="M4 3a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h7v1.5H8a1 1 0 1 0 0 2h8a1 1 0 1 0 0-2h-3V18h7a2 2 0 0 0 2-2V5a2 2 0 0 0-2-2H4Zm5.7 4.7L12 10l2.3-2.3a1 1 0 1 1 1.4 1.4L13.4 11.4l2.3 2.3a1 1 0 1 1-1.4 1.4L12 12.8l-2.3 2.3a1 1 0 1 1-1.4-1.4l2.3-2.3-2.3-2.3a1 1 0 0 1 1.4-1.4Z"/></svg>`;
const EYE_ICON_SVG = `<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/></svg>`;
const SEND_CHAT_SVG = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11Z"/><path d="m21.854 2.147-10.94 10.939"/></svg>`;
const CHECK_ICON_SVG = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"/></svg>`;
const INFO_ICON_SVG = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9.5"/><path d="M12 16v-4.2"/><circle cx="12" cy="8.2" r="0.6" fill="currentColor" stroke="none"/></svg>`;
const SSE_RPC_APP_ID = "1026525568344264724";
const SSE_RPC_SOCKET_ID = "ScreenShareEnhanced";

type StreamMode = "game" | "screen" | "custom";
type PickerTab = "apps" | "screens" | "devices";
type FpsOption = 15 | 30 | 60 | 80 | 120;

interface BitratePreset {
    id: string;
    label: string;
    bps: number; // 0 = auto
    valueText: string;
}

const BITRATE_PRESETS: BitratePreset[] = [
    { id: "auto", label: "Automático", bps: 0, valueText: "Auto" },
    { id: "saver", label: "Ahorro", bps: 4_000_000, valueText: "4 Mbps" },
    { id: "standard", label: "Estándar", bps: 8_000_000, valueText: "8 Mbps" },
    { id: "cinema", label: "Cine", bps: 12_000_000, valueText: "12 Mbps" },
    { id: "gameplay", label: "Gameplay", bps: 18_000_000, valueText: "18 Mbps" },
    { id: "extreme", label: "Extremo", bps: 25_000_000, valueText: "25 Mbps" },
    { id: "unlimited", label: "Máximo", bps: 40_000_000, valueText: "40 Mbps" }
];

interface StreamConfig {
    mode: StreamMode;
    height: 720 | 1080 | 1440 | 2160;
    fps: FpsOption;
    bitrateId: string;
    muted: boolean;
}

const currentConfig: StreamConfig = {
    mode: "custom",
    height: 1080,
    fps: 60,
    bitrateId: "auto",
    muted: false
};

let detectedMaxRefreshHz = 60;
let firewallStatus: { supported: boolean; allowed: boolean } = { supported: false, allowed: true };

async function requestFirewallAllow(onUpdated?: () => void): Promise<void> {
    const native = getNative();
    if (!native?.allowInFirewall) {
        onUpdated?.();
        return;
    }
    try {
        const res = await native.allowInFirewall();
        if (res?.allowed) {
            firewallStatus = { supported: true, allowed: true };
        }
        showToast(res?.message || (res?.ok ? "Permisos de Firewall activados." : "No se pudieron aplicar los permisos."));
    } catch (err: any) {
        showToast(`Error pidiendo permisos de Firewall: ${err?.message || "desconocido"}`);
    } finally {
        onUpdated?.();
    }
}

function isLocalOnlyUrl(url: string): boolean {
    try {
        const host = new URL(url).hostname.toLowerCase();
        return (
            host === "localhost" ||
            host === "127.0.0.1" ||
            host === "::1" ||
            host.startsWith("10.") ||
            host.startsWith("192.168.") ||
            /^172\.(1[6-9]|2\d|3[01])\./.test(host)
        );
    } catch {
        return false;
    }
}

function configToProfile(cfg: StreamConfig): ShareProfile {
    const height = cfg.mode === "game" ? 1440 : cfg.mode === "screen" ? 1440 : cfg.height;
    const width = Math.round((height * 16) / 9);
    const desiredFps = cfg.mode === "game" ? 60 : cfg.mode === "screen" ? 15 : cfg.fps;
    const fps = Math.min(desiredFps, detectedMaxRefreshHz > 0 ? detectedMaxRefreshHz : 60);
    const isDetail = cfg.mode === "screen" || fps <= 15;

    const autoBitrateBps = isDetail
        ? 10_000_000
        : height >= 2160
            ? 24_000_000
            : height >= 1440
                ? (fps >= 60 ? 18_000_000 : 12_000_000)
                : height >= 1080
                    ? (fps >= 80 ? 18_000_000 : fps >= 60 ? 12_000_000 : 8_000_000)
                    : 5_000_000;

    const preset = BITRATE_PRESETS.find(b => b.id === cfg.bitrateId);
    const maxBitrateBps = preset && preset.bps > 0 ? preset.bps : autoBitrateBps;
    const minBitrateBps = Math.round(maxBitrateBps * 0.5);
    const label = cfg.mode === "game" ? "Juegos" : cfg.mode === "screen" ? "Compartir pantalla" : "Personalizados";

    return {
        id: cfg.mode === "game" ? "game" : cfg.mode === "screen" ? "text" : "auto",
        label,
        subtitle: `${height === 2160 ? "Fuente" : `${height}p`} • ${fps}fps`,
        width,
        height,
        fps,
        maxBitrateBps,
        minBitrateBps,
        opusBitrateBps: 192_000,
        contentHint: isDetail ? "detail" : "motion",
        degradationPreference: isDetail ? "maintain-resolution" : "maintain-framerate"
    };
}

interface ActiveShareState {
    starting: boolean;
    preparingLink?: boolean;
    pendingChatSend?: boolean;
    pendingChatChannelId?: string | null;
    inviteSentFlash?: boolean;
    inviteFlashTimer?: number | null;
    tunnelError?: string | null;
    tunnelWaitTimer?: number | null;
    startedAtMs: number;
    voiceChannelId: string | null;
    guildId: string | null;
    isDmCall: boolean;
    stream: MediaStream | null;
    nativeGpuMode: boolean;
    daemonInfo?: { controlPort: number; token: string } | null;
    nativeStatsTimer: number | null;
    previewThumbUrl?: string;
    source: NativeCaptureSource | null;
    deviceId?: string;
    room: RoomInfo | null;
    sourceTitle: string;
    channelName: string;
    channelPath: string;
    hostName: string;
    audioMode: string;
    status: string;
    stats: StreamStats | null;
    hostSession: ScreenShareHostSession | null;
    wasapiHandle: WasapiTrackHandle | null;
    audioTrack: MediaStreamTrack | null;
    watchdogTimer: number | null;
    recovering: boolean;
}

const inviteMessages: Array<{ channelId: string; messageId: string }> = [];

let activeShare: ActiveShareState | null = null;
let startSeq = 0;
let rpcActive = false;
let rpcLastKey = "";
let overlayRoot: HTMLElement | null = null;
let overlayVideoEl: HTMLVideoElement | null = null;
let overlayStatsEl: HTMLElement | null = null;
let overlayResFpsEl: HTMLElement | null = null;
let overlayViewersCountEl: HTMLElement | null = null;
let overlayViewersPopEl: HTMLElement | null = null;
let overlayWarnEl: HTMLElement | null = null;
let overlaySendBtnEl: HTMLButtonElement | null = null;
let overlayRoutingEl: HTMLButtonElement | null = null;
let overlayInfoBtnEl: HTMLButtonElement | null = null;
let overlayInfoPopEl: HTMLElement | null = null;
let routingInfoCleanup: (() => void) | null = null;
let activeMenuCleanup: (() => void) | null = null;
let pickerModalRoot: HTMLElement | null = null;
let pickerKeyHandler: ((ev: KeyboardEvent) => void) | null = null;
let focusCleanup: (() => void) | null = null;
let nativePreviewCleanup: (() => void) | null = null;
let domObserver: MutationObserver | null = null;
let prewarmStartTimer: number | null = null;
let domSyncTimer: number | null = null;

let pipLeft = Math.max(24, window.innerWidth - 452);
let pipTop = Math.max(24, window.innerHeight - 280);
let pipWidth = 420;

async function deleteInviteMessages(): Promise<void> {
    if (!inviteMessages.length) return;
    const toDelete = inviteMessages.splice(0, inviteMessages.length);
    const RestAPI = getRestAPI();
    if (!RestAPI?.del) return;
    for (const msg of toDelete) {
        try {
            await RestAPI.del({ url: `/channels/${msg.channelId}/messages/${msg.messageId}` });
        } catch {}
    }
}

function buildLocalWatchUrl(room?: RoomInfo | null): string | undefined {
    if (!room) return undefined;
    const baseWs = room.lanWsUrl || room.localWsUrl;
    if (!baseWs) return undefined;
    try {
        const u = new URL(baseWs);
        const proto = u.protocol === "wss:" ? "https:" : "http:";
        return `${proto}//${u.host}/watch?room=${encodeURIComponent(room.roomId)}&token=${encodeURIComponent(room.joinToken)}`;
    } catch {
        return undefined;
    }
}

/**
 * The daemon already verifies Cloudflare Quick Tunnel DNS (via DoH, avoiding OS negative caching)
 * and `/health` before returning `room.watchUrl`. Avoid spamming premature browser `fetch()` calls
 * that could poison Chromium/Windows DNS cache with NXDOMAIN.
 */
async function waitForUrlReady(url: string): Promise<void> {
    if (!/^https:\/\/.*trycloudflare\.com/i.test(url)) return;
    await new Promise(r => window.setTimeout(r, 250));
}

/**
 * Sends a SINGLE clean invite message `[Ver pantalla de <user>](url)`.
 * Discord automatically generates the single golden-bar OpenGraph embed with the blurred `/preview.jpg`
 * for EVERYONE (with or without the plugin) — no duplicate file attachment uploaded!
 */
async function postFormattedInvite(
    channelId: string,
    labelText: string,
    watchUrl: string
): Promise<boolean> {
    await waitForUrlReady(watchUrl);
    const content = `[${labelText}](${watchUrl})`;
    const RestAPI = getRestAPI();
    if (!RestAPI?.post) {
        try {
            await sendMessage(channelId, { content });
            return true;
        } catch (err) {
            console.warn("[ScreenShareEnhanced] Error publicando enlace en chat:", err);
            return false;
        }
    }

    try {
        const nonce = String((BigInt(Date.now()) - 1420070400000n) << 22n);
        const postRes: any = await RestAPI.post({
            url: `/channels/${channelId}/messages`,
            body: {
                channel_id: channelId,
                content,
                nonce,
                sticker_ids: [],
                type: 0
            }
        });
        const msgId = postRes?.body?.id ? String(postRes.body.id) : null;
        if (msgId) {
            inviteMessages.push({ channelId, messageId: msgId });
        }
        return true;
    } catch (err) {
        console.warn("[ScreenShareEnhanced] Error publicando enlace en chat:", err);
        try {
            await sendMessage(channelId, { content });
            return true;
        } catch {
            return false;
        }
    }
}

function closeActiveMenu() {
    if (activeMenuCleanup) {
        activeMenuCleanup();
        activeMenuCleanup = null;
    }
}

/* === Exact Discord-Clone Nested Settings Menu (Golden Radios + Bitrate + 80fps + Hz Lock) === */
function openSettingsMenu(
    anchorEl: HTMLElement,
    onConfigChanged: () => void,
    extras?: { loopbackOk?: boolean; watchUrl?: string; localWatchUrl?: string }
) {
    if (activeMenuCleanup) {
        closeActiveMenu();
        return;
    }

    const menu = document.createElement("div");
    menu.className = "sse-menu";
    menu.addEventListener("click", e => e.stopPropagation());
    menu.addEventListener("mousedown", e => e.stopPropagation());

    let openSubmenu: HTMLElement | null = null;
    const closeSubmenu = () => {
        if (openSubmenu) {
            openSubmenu.remove();
            openSubmenu = null;
        }
    };

    const showSubmenu = (
        parentItem: HTMLElement,
        items: Array<{ label: string; value?: string; checked?: boolean; disabled?: boolean; onClick: () => void }>
    ) => {
        closeSubmenu();
        const sub = document.createElement("div");
        sub.className = "sse-submenu";
        sub.addEventListener("click", e => e.stopPropagation());
        sub.addEventListener("mousedown", e => e.stopPropagation());
        for (const it of items) {
            const btn = document.createElement("button");
            btn.type = "button";
            btn.className = "sse-menu-item";
            btn.disabled = Boolean(it.disabled);
            const lbl = document.createElement("span");
            lbl.textContent = it.label;
            btn.appendChild(lbl);
            if (it.value) {
                const val = document.createElement("span");
                val.className = "sse-menu-value";
                val.textContent = it.value;
                btn.appendChild(val);
            }
            if (it.checked !== undefined) {
                const radio = document.createElement("span");
                radio.className = `sse-radio${it.checked ? " checked" : ""}`;
                btn.appendChild(radio);
            }
            btn.onclick = () => {
                if (it.disabled) return;
                it.onClick();
                renderMenu();
                onConfigChanged();
            };
            sub.appendChild(btn);
        }
        document.body.appendChild(sub);

        const rect = parentItem.getBoundingClientRect();
        const subW = sub.offsetWidth || 220;
        const subH = sub.offsetHeight || 190;
        const left = rect.left - subW - 6 >= 8 ? rect.left - subW - 6 : rect.right + 6;
        const top = Math.min(Math.max(8, rect.top), window.innerHeight - subH - 8);
        sub.style.left = `${left}px`;
        sub.style.top = `${top}px`;
        openSubmenu = sub;
    };

    const positionMenu = () => {
        const rect = anchorEl.getBoundingClientRect();
        const mw = menu.offsetWidth || 280;
        const mh = menu.offsetHeight || 340;
        const left = Math.min(Math.max(8, rect.right - mw), window.innerWidth - mw - 8);
        const top = rect.top - mh - 10 >= 8 ? rect.top - mh - 10 : Math.min(rect.bottom + 8, window.innerHeight - mh - 8);
        menu.style.left = `${left}px`;
        menu.style.top = `${top}px`;
    };

    const makeModeItem = (mode: StreamMode, title: string, desc?: string) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "sse-menu-item";
        const text = document.createElement("div");
        text.className = "sse-menu-text";
        const strong = document.createElement("span");
        strong.textContent = title;
        text.appendChild(strong);
        if (desc) {
            const sub = document.createElement("span");
            sub.className = "sse-menu-sub";
            sub.textContent = desc;
            text.appendChild(sub);
        }
        const radio = document.createElement("span");
        radio.className = `sse-radio${currentConfig.mode === mode ? " checked" : ""}`;
        btn.append(text, radio);
        btn.onclick = () => {
            currentConfig.mode = mode;
            if (mode === "game") {
                currentConfig.height = 1440;
                currentConfig.fps = 60;
            } else if (mode === "screen") {
                currentConfig.height = 1440;
                currentConfig.fps = 15;
            }
            closeSubmenu();
            renderMenu();
            onConfigChanged();
        };
        btn.onmouseenter = closeSubmenu;
        return btn;
    };

    const renderMenu = () => {
        closeSubmenu();
        menu.innerHTML = "";

        const hdr = document.createElement("div");
        hdr.className = "sse-menu-header";
        hdr.textContent = "Modo de transmisión";
        menu.append(
            hdr,
            makeModeItem("game", "Juegos", "Vídeo más fluido (1440p, 60 FPS)"),
            makeModeItem("screen", "Compartir pantalla", "Texto más claro (Fuente, 15 FPS)"),
            makeModeItem("custom", "Personalizados")
        );

        const sep1 = document.createElement("div");
        sep1.className = "sse-menu-sep";
        menu.appendChild(sep1);

        // Resolution submenu
        const resItem = document.createElement("button");
        resItem.type = "button";
        resItem.className = "sse-menu-item";
        resItem.innerHTML = `<span>Resolución de la pantalla</span><span>›</span>`;
        const openRes = () => showSubmenu(resItem, [
            { label: "720p", checked: currentConfig.height === 720, onClick: () => { currentConfig.mode = "custom"; currentConfig.height = 720; } },
            { label: "1080p", checked: currentConfig.height === 1080, onClick: () => { currentConfig.mode = "custom"; currentConfig.height = 1080; } },
            { label: "1440p", checked: currentConfig.height === 1440, onClick: () => { currentConfig.mode = "custom"; currentConfig.height = 1440; } },
            { label: "Fuente (4K)", checked: currentConfig.height === 2160, onClick: () => { currentConfig.mode = "custom"; currentConfig.height = 2160; } }
        ]);
        resItem.onmouseenter = openRes;
        resItem.onclick = openRes;

        // Frame rate submenu (includes 80 FPS + locks unsupported rates above detected monitor Hz!)
        const fpsItem = document.createElement("button");
        fpsItem.type = "button";
        fpsItem.className = "sse-menu-item";
        fpsItem.innerHTML = `<span>Tasa de fotogramas</span><span>›</span>`;
        const maxHz = detectedMaxRefreshHz > 0 ? detectedMaxRefreshHz : 60;
        const fpsOptions: FpsOption[] = [15, 30, 60, 80, 120];
        const openFps = () => showSubmenu(
            fpsItem,
            fpsOptions.map(f => {
                const unsupported = f > maxHz;
                return {
                    label: `${f} FPS`,
                    value: unsupported ? `Máx ${maxHz} Hz` : undefined,
                    checked: !unsupported && currentConfig.fps === f,
                    disabled: unsupported,
                    onClick: () => { currentConfig.mode = "custom"; currentConfig.fps = f; }
                };
            })
        );
        fpsItem.onmouseenter = openFps;
        fpsItem.onclick = openFps;

        // Bitrate submenu (Automático first + labelled presets with value on the right!)
        const brItem = document.createElement("button");
        brItem.type = "button";
        brItem.className = "sse-menu-item";
        brItem.innerHTML = `<span>Tasa de bits (Bitrate)</span><span>›</span>`;
        const openBr = () => showSubmenu(
            brItem,
            BITRATE_PRESETS.map(b => ({
                label: b.label,
                value: b.valueText,
                checked: currentConfig.bitrateId === b.id,
                onClick: () => { currentConfig.bitrateId = b.id; }
            }))
        );
        brItem.onmouseenter = openBr;
        brItem.onclick = openBr;

        menu.append(resItem, fpsItem, brItem);

        const sep2 = document.createElement("div");
        sep2.className = "sse-menu-sep";
        menu.appendChild(sep2);

        const muteItem = document.createElement("button");
        muteItem.type = "button";
        muteItem.className = "sse-menu-item";
        const muteLbl = document.createElement("span");
        muteLbl.textContent = "Silenciar audio de transmisión";
        const check = document.createElement("span");
        check.className = `sse-check${currentConfig.muted ? " checked" : ""}`;
        check.textContent = currentConfig.muted ? "✓" : "";
        muteItem.append(muteLbl, check);
        muteItem.onmouseenter = closeSubmenu;
        muteItem.onclick = () => {
            currentConfig.muted = !currentConfig.muted;
            if (activeShare?.audioTrack) {
                activeShare.audioTrack.enabled = !currentConfig.muted;
            }
            renderMenu();
            onConfigChanged();
        };

        const advItem = document.createElement("button");
        advItem.type = "button";
        advItem.className = "sse-menu-item";
        advItem.innerHTML = `<span>Avanzado</span><span>›</span>`;
        const openAdv = () => showSubmenu(advItem, [
            ...(extras?.watchUrl ? [{
                label: "Copiar enlace de sala",
                onClick: () => copyWithToast(extras.watchUrl!, "Enlace copiado")
            }] : []),
            ...(extras?.localWatchUrl && extras.localWatchUrl !== extras.watchUrl ? [{
                label: "Copiar enlace local (LAN)",
                onClick: () => copyWithToast(extras.localWatchUrl!, "Enlace local copiado")
            }] : []),
            {
                label: "Mostrar stats en hover",
                checked: Boolean(settings.store.showStatsHud),
                onClick: () => {
                    settings.store.showStatsHud = !settings.store.showStatsHud;
                    if (overlayStatsEl) overlayStatsEl.style.display = settings.store.showStatsHud ? "inline-flex" : "none";
                }
            },
            ...(firewallStatus.supported ? [{
                label: firewallStatus.allowed ? "Firewall P2P: Permitido ✓" : "Permitir en Firewall (P2P)",
                checked: firewallStatus.allowed,
                onClick: () => { void requestFirewallAllow(onConfigChanged); }
            }] : []),
            {
                label: extras?.loopbackOk === false ? "Loopback estándar" : "Audio WASAPI sin eco",
                checked: true,
                onClick: () => {}
            }
        ]);
        advItem.onmouseenter = openAdv;
        advItem.onclick = openAdv;

        menu.append(muteItem, advItem);
        positionMenu();
    };

    document.body.appendChild(menu);
    anchorEl.classList.add("open");
    overlayRoot?.classList.add("menu-open");
    renderMenu();

    const onOutside = (ev: MouseEvent) => {
        if (!menu.contains(ev.target as Node) && !anchorEl.contains(ev.target as Node) && (!openSubmenu || !openSubmenu.contains(ev.target as Node))) {
            closeActiveMenu();
        }
    };
    window.setTimeout(() => document.addEventListener("mousedown", onOutside, true), 0);

    activeMenuCleanup = () => {
        document.removeEventListener("mousedown", onOutside, true);
        closeSubmenu();
        menu.remove();
        anchorEl.classList.remove("open");
        overlayRoot?.classList.remove("menu-open");
    };
}

function buildIceServers(): RTCIceServer[] {
    const servers: RTCIceServer[] = [
        { urls: "stun:stun.l.google.com:19302" },
        { urls: "stun:stun.cloudflare.com:3478" }
    ];
    const rawTurn = String(settings.store.customTurnUrl || "").trim();
    if (rawTurn) {
        const lower = rawTurn.toLowerCase();
        // UDP-only policy: avoid TCP/TLS TURN latency and head-of-line blocking
        if (!lower.startsWith("turns:") && !lower.includes("transport=tcp")) {
            const hp = rawTurn.replace(/^turn:/i, "").split("?")[0].trim();
            if (hp) {
                const entry: RTCIceServer = { urls: `turn:${hp}?transport=udp` };
                const u = String(settings.store.customTurnUser || "").trim();
                const p = String(settings.store.customTurnPass || "").trim();
                if (u) entry.username = u;
                if (p) entry.credential = p;
                servers.push(entry);
            }
        }
    }
    return servers;
}

function syncVoiceCallButtonLiveState() {
    const btns = document.querySelectorAll<HTMLButtonElement>("[data-sse-call-btn]");
    for (const btn of btns) {
        btn.classList.toggle("live", Boolean(activeShare));
        const dot = btn.querySelector<HTMLElement>(".sse-live-dot");
        if (dot) dot.style.display = activeShare ? "block" : "none";
    }
}

async function acquireCaptureStream(
    source: NativeCaptureSource | null,
    profile: ShareProfile,
    deviceId?: string
): Promise<MediaStream> {
    if (deviceId) {
        return navigator.mediaDevices.getUserMedia({
            audio: false,
            video: {
                deviceId: { exact: deviceId },
                width: { ideal: profile.width },
                height: { ideal: profile.height },
                frameRate: { ideal: profile.fps, max: profile.fps }
            }
        });
    }
    if (!source) {
        throw new Error("Selecciona una fuente para transmitir.");
    }
    // Linux Wayland / Hyprland portal capture uses getDisplayMedia (triggers xdg-desktop-portal chooser)
    if (source.id === "wayland-portal" && typeof navigator.mediaDevices?.getDisplayMedia === "function") {
        return navigator.mediaDevices.getDisplayMedia({
            audio: false,
            video: {
                width: { ideal: profile.width, max: profile.width },
                height: { ideal: profile.height, max: profile.height },
                frameRate: { ideal: profile.fps, max: profile.fps }
            }
        });
    }
    // Never pass brittle minFrameRate on desktopCapturer — it throws OverconstrainedError on 60 Hz or fullscreen transitions!
    const videoConstraints: any = {
        mandatory: {
            chromeMediaSource: "desktop",
            chromeMediaSourceId: source.electronSourceId || source.id,
            maxWidth: profile.width,
            maxHeight: profile.height,
            maxFrameRate: profile.fps
        }
    };
    try {
        return await navigator.mediaDevices.getUserMedia({ audio: false, video: videoConstraints });
    } catch {
        // Fallback without resolution/fps cap so capture always recovers cleanly on any GPU/Hz
        return navigator.mediaDevices.getUserMedia({
            audio: false,
            video: {
                mandatory: {
                    chromeMediaSource: "desktop",
                    chromeMediaSourceId: source.electronSourceId || source.id
                }
            } as any
        });
    }
}

/**
 * Destructively blurs a preview image so text is completely unreadable and unrecoverable:
 * 1) Downscales to ~48px wide (destroys high-frequency glyph detail).
 * 2) Upscales back to 640px wide with a heavy canvas blur filter and oversized draw rect (no dark border).
 */
function blurImageDataUrl(dataUrl: string): Promise<string> {
    return new Promise(resolve => {
        try {
            const img = new Image();
            img.onload = () => {
                try {
                    const iw = img.naturalWidth || img.width || 640;
                    const ih = img.naturalHeight || img.height || 360;
                    const aspect = ih / iw;

                    // Pass 1: moderate downscale blurs text while keeping UI/game shapes softly recognizable
                    const tinyW = 104;
                    const tinyH = Math.max(48, Math.round(tinyW * aspect));
                    const tinyCanvas = document.createElement("canvas");
                    tinyCanvas.width = tinyW;
                    tinyCanvas.height = tinyH;
                    const tctx = tinyCanvas.getContext("2d");
                    if (!tctx) { resolve(dataUrl); return; }
                    tctx.imageSmoothingEnabled = true;
                    tctx.imageSmoothingQuality = "high";
                    tctx.drawImage(img, 0, 0, tinyW, tinyH);

                    // Pass 2: upscale with balanced blur (oversized draw avoids dark vignette edges)
                    const outW = 640;
                    const outH = Math.max(180, Math.round(outW * aspect));
                    const outCanvas = document.createElement("canvas");
                    outCanvas.width = outW;
                    outCanvas.height = outH;
                    const octx = outCanvas.getContext("2d");
                    if (!octx) { resolve(dataUrl); return; }
                    octx.imageSmoothingEnabled = true;
                    octx.imageSmoothingQuality = "high";
                    const pad = 16;
                    octx.filter = "blur(8px)";
                    octx.drawImage(tinyCanvas, -pad, -pad, outW + pad * 2, outH + pad * 2);
                    octx.filter = "none";
                    // Subtle warm-dark glass tint matching Discord chat aesthetic
                    octx.fillStyle = "rgba(8, 10, 16, 0.22)";
                    octx.fillRect(0, 0, outW, outH);

                    // Bake a sleek translucent black + metallic gold circular Play button right in the center
                    const cx = outW / 2;
                    const cy = outH / 2;
                    const r = Math.max(32, Math.round(Math.min(outW, outH) * 0.13));

                    // Soft golden outer glow
                    octx.save();
                    octx.shadowColor = "rgba(245, 197, 66, 0.52)";
                    octx.shadowBlur = 24;
                    octx.beginPath();
                    octx.arc(cx, cy, r, 0, Math.PI * 2);
                    octx.fillStyle = "rgba(0, 0, 0, 0.72)";
                    octx.fill();
                    octx.restore();

                    // Metallic gold ring
                    octx.beginPath();
                    octx.arc(cx, cy, r, 0, Math.PI * 2);
                    octx.lineWidth = 3;
                    const ringGrad = octx.createLinearGradient(cx - r, cy - r, cx + r, cy + r);
                    ringGrad.addColorStop(0, "#ffe494");
                    ringGrad.addColorStop(0.5, "#f5c542");
                    ringGrad.addColorStop(1, "#b8790f");
                    octx.strokeStyle = ringGrad;
                    octx.stroke();

                    // Crisp centered Play triangle (nudged slightly right for optical balance)
                    const triSize = r * 0.52;
                    const ox = cx + r * 0.08;
                    octx.beginPath();
                    octx.moveTo(ox - triSize * 0.72, cy - triSize * 0.92);
                    octx.lineTo(ox + triSize * 0.98, cy);
                    octx.lineTo(ox - triSize * 0.72, cy + triSize * 0.92);
                    octx.closePath();
                    octx.fillStyle = "#ffe08a";
                    octx.fill();

                    resolve(outCanvas.toDataURL("image/jpeg", 0.82));
                } catch {
                    resolve(dataUrl);
                }
            };
            img.onerror = () => resolve(dataUrl);
            img.src = dataUrl;
        } catch {
            resolve(dataUrl);
        }
    });
}

function captureStreamSnapshotDataUrl(stream: MediaStream): Promise<string | null> {
    return new Promise(resolve => {
        try {
            const v = document.createElement("video");
            v.muted = true;
            v.playsInline = true;
            v.srcObject = stream;
            const timer = window.setTimeout(() => { v.srcObject = null; resolve(null); }, 1500);
            v.onloadeddata = () => {
                window.clearTimeout(timer);
                try {
                    const canvas = document.createElement("canvas");
                    const tw = Math.min(960, v.videoWidth || 640);
                    const th = Math.round(tw * ((v.videoHeight || 360) / (v.videoWidth || 640)));
                    canvas.width = tw;
                    canvas.height = th;
                    const ctx = canvas.getContext("2d");
                    ctx?.drawImage(v, 0, 0, tw, th);
                    const dataUrl = canvas.toDataURL("image/jpeg", 0.78);
                    v.srcObject = null;
                    resolve(dataUrl);
                } catch {
                    v.srcObject = null;
                    resolve(null);
                }
            };
            v.play().catch(() => {});
        } catch {
            resolve(null);
        }
    });
}

function applyLiveConfigToActiveShare() {
    if (!activeShare) return;
    const p = configToProfile(currentConfig);
    if (activeShare.nativeGpuMode) {
        const native = getNative();
        if (native?.updateNativeStreamConfig) {
            void native.updateNativeStreamConfig({
                width: p.width,
                height: p.height,
                fps: p.fps,
                bitrateBps: p.maxBitrateBps
            }).catch(() => {});
        }
        if (activeShare.stats) {
            activeShare.stats = {
                ...activeShare.stats,
                width: p.width,
                height: p.height,
                fps: p.fps
            };
        }
        updateOverlayStats();
        return;
    }
    const vTrack = activeShare.stream?.getVideoTracks()[0];
    if (vTrack) {
        void vTrack.applyConstraints({
            width: { ideal: p.width, max: p.width },
            height: { ideal: p.height, max: p.height },
            frameRate: { ideal: p.fps, max: p.fps }
        }).catch(() => {});
    }
    void activeShare.hostSession?.updateProfile(p);
    updateOverlayStats();
}

function getFluxDispatcher(): { dispatch?: (action: any) => void } | null {
    const w = window as any;
    return w.Vencord?.Webpack?.Common?.FluxDispatcher || null;
}

/**
 * Resolves the voice/DM call channel the user is actually connected to (works for server voice,
 * 1:1 DMs, and Group DMs — even if the user is currently viewing a different text channel!).
 */
function getActiveVoiceChannel(): { id: string; name: string; guildId: string | null; isDm: boolean; path: string } | null {
    try {
        const SelectedChannelStore = getCommonStore("SelectedChannelStore");
        const ChannelStore = getCommonStore("ChannelStore");
        const voiceId: string | null = SelectedChannelStore?.getVoiceChannelId?.() || null;
        if (voiceId) {
            const vc = ChannelStore?.getChannel?.(voiceId);
            if (vc) {
                const isDm = vc.type === 1 || vc.type === 3 || !vc.guild_id;
                const guildId = isDm ? null : String(vc.guild_id);
                const name = vc.name || (vc.type === 1 ? "Llamada directa" : vc.type === 3 ? "Llamada grupal" : "Llamada");
                const path = guildId ? `/channels/${guildId}/${vc.id}` : `/channels/@me/${vc.id}`;
                return { id: String(vc.id), name, guildId, isDm, path };
            }
        }
    } catch {}

    const ch: any = getCurrentChannel();
    if (!ch?.id) return null;
    const isDm = ch.type === 1 || ch.type === 3 || !ch.guild_id;
    const guildId = isDm ? null : String(ch.guild_id);
    const name = ch.name || (ch.type === 1 ? "Llamada directa" : ch.type === 3 ? "Llamada grupal" : "Llamada");
    const path = guildId ? `/channels/${guildId}/${ch.id}` : `/channels/@me/${ch.id}`;
    return { id: String(ch.id), name, guildId, isDm, path };
}

function clearRichPresence() {
    if (!rpcActive) return;
    rpcActive = false;
    rpcLastKey = "";
    try {
        getFluxDispatcher()?.dispatch?.({
            type: "LOCAL_ACTIVITY_UPDATE",
            activity: null,
            socketId: SSE_RPC_SOCKET_ID
        });
    } catch {}
}

function updateRichPresence(state: ActiveShareState | null) {
    if (!state || state.starting || !settings.store.enableRichPresence) {
        clearRichPresence();
        return;
    }
    const p = configToProfile(currentConfig);
    const resText = (state.stats?.height || p.height) >= 2160 ? "Fuente" : `${state.stats?.height || p.height}p`;
    const fpsVal = Math.round(state.stats?.fps || p.fps);
    const viewers = Math.max(0, state.stats?.viewers ?? 0);
    const details = state.sourceTitle.slice(0, 128);
    const stateText = viewers > 0
        ? `En directo · ${resText} ${fpsVal} FPS · ${viewers} viendo`
        : `En directo · ${resText} ${fpsVal} FPS`;

    // Build join-call deep link (Discord itself enforces server/DM membership — we NEVER leak the secret watch token on public RPC!)
    const joinCallUrl = state.voiceChannelId
        ? (state.guildId
            ? `https://discord.com/channels/${state.guildId}/${state.voiceChannelId}`
            : `https://discord.com/channels/@me/${state.voiceChannelId}`)
        : null;

    const key = `${details}|${stateText}|${joinCallUrl || ""}|${viewers}`;
    if (rpcActive && key === rpcLastKey) return;

    const activity: Record<string, any> = {
        application_id: SSE_RPC_APP_ID,
        name: "ScreenShare Enhanced",
        type: 3, // WATCHING
        status_display_type: 2,
        details,
        state: stateText,
        flags: 1,
        timestamps: { start: state.startedAtMs },
        party: {
            id: `sse-${state.guildId || "dm"}-${state.voiceChannelId || state.room?.roomId || "call"}`,
            size: [Math.max(1, viewers + 1), 20]
        }
    };

    if (joinCallUrl) {
        activity.buttons = [state.isDmCall ? "Ir a la llamada" : "Unirse a la llamada"];
        activity.metadata = { button_urls: [joinCallUrl] };
    }

    try {
        getFluxDispatcher()?.dispatch?.({
            type: "LOCAL_ACTIVITY_UPDATE",
            activity,
            socketId: SSE_RPC_SOCKET_ID
        });
        rpcActive = true;
        rpcLastKey = key;
    } catch {}
}

function resolveViewerResFpsLabel(st: StreamStats | null): string {
    const p = configToProfile(currentConfig);
    const h = st?.height || p.height;
    const res = h >= 2160 ? "Fuente" : `${h}p`;
    const fps = st?.fps ? Math.round(st.fps) : p.fps;
    return `${res} • ${fps} FPS`;
}

function getEffectiveRoutingSummary(state: ActiveShareState): RoutingSummary {
    const fromStats = state.stats?.routing;
    if (fromStats) return fromStats;
    const p = configToProfile(currentConfig);
    const watchUrl = state.room?.watchUrl || "";
    const tunnelProvider = /trycloudflare\.com/i.test(watchUrl)
        ? "cloudflare"
        : /localhost\.run|lhr\.life/i.test(watchUrl)
            ? "localhost.run"
            : watchUrl && !isLocalOnlyUrl(watchUrl)
                ? "custom"
                : "none";
    const turnConfigured = Boolean(String(settings.store.customTurnUrl || "").trim());
    const uploadBudgetMbps = Number(settings.store.uploadBudgetMbps || 0) || 0;
    const isTurn = state.stats?.linkType === "Relay TURN";
    const total = Math.max(0, state.stats?.viewers ?? 0);
    return {
        direct: isTurn ? 0 : total,
        swarm: 0,
        turn: isTurn ? total : 0,
        relayCf: 0,
        relaySsh: 0,
        queued: 0,
        tunnelProvider,
        turnConfigured,
        uploadBudgetMbps,
        effectiveBitrateBps: p.maxBitrateBps,
        hostMaxBitrateBps: p.maxBitrateBps,
        qualityCapReason: state.stats?.qualityCapReason || null,
        bridges: [],
        viewers: (state.stats?.viewerNames || []).map(name => ({
            name,
            mode: isTurn ? "turn" : "direct",
            natTier: 1,
            parentName: null,
            childrenCount: 0,
            rttMs: state.stats?.rttMs ?? null,
            lossPct: state.stats?.packetsLost ?? 0
        }))
    };
}

function formatShortRouteBadge(r: RoutingSummary, starting: boolean): { text: string; tone: "idle" | "p2p" | "swarm" | "relay" } {
    if (starting) return { text: "Iniciando", tone: "idle" };
    const irohD = r.irohDirect ?? 0;
    const irohR = r.irohRelay ?? 0;
    const parts: string[] = [];
    if (irohD > 0) parts.push(`iroh P2P (${irohD})`);
    if (r.direct > 0) parts.push(`WebRTC (${r.direct})`);
    if (r.swarm > 0) parts.push(`Puente (${r.swarm})`);
    if (r.turn > 0) parts.push(`TURN (${r.turn})`);
    if (irohR > 0) parts.push(`iroh Relay (${irohR})`);
    if (r.relayCf > 0) parts.push(`Relay CF (${r.relayCf})`);
    if (r.relaySsh > 0) parts.push(`Relay SSH (${r.relaySsh})`);
    if (r.queued > 0) parts.push(`Cola (${r.queued})`);
    if (parts.length === 0) return { text: "Listo • iroh P2P", tone: "idle" };
    const tone: "p2p" | "swarm" | "relay" =
        (irohR > 0 || r.relayCf > 0 || r.relaySsh > 0) ? "relay" : r.swarm > 0 ? "swarm" : "p2p";
    return { text: parts.join(" · "), tone };
}

function formatModeLabel(mode: string): string {
    switch (mode) {
        case "iroh-direct": return "iroh P2P (QUIC)";
        case "iroh-relay": return "iroh Relay (QUIC)";
        case "direct": return "WebRTC Directo";
        case "swarm": return "Puente Swarm";
        case "turn": return "TURN UDP";
        case "relay-cf": return "Relay Cloudflare";
        case "relay-ssh": return "Relay SSH";
        case "queued": return "En cola";
        default: return mode;
    }
}

function formatNatTierLabel(tier: number): string {
    if (tier === 0) return "IP pública";
    if (tier === 1) return "Directo";
    return "CGNAT/Relay";
}

function closeRoutingInfoPopover() {
    if (routingInfoCleanup) {
        routingInfoCleanup();
        routingInfoCleanup = null;
    }
    if (overlayInfoPopEl) {
        overlayInfoPopEl.remove();
        overlayInfoPopEl = null;
    }
    overlayInfoBtnEl?.classList.remove("active");
    if (!activeMenuCleanup) {
        overlayRoot?.classList.remove("menu-open");
    }
}

function renderRoutingInfoPopover(pop: HTMLElement, state: ActiveShareState) {
    const r = getEffectiveRoutingSummary(state);
    pop.innerHTML = "";

    const header = document.createElement("div");
    header.className = "sse-rpop-header";
    const hTitle = document.createElement("span");
    hTitle.className = "sse-rpop-title";
    hTitle.textContent = "Enrutamiento adaptativo";
    const hBr = document.createElement("span");
    hBr.className = "sse-rpop-bitrate";
    const effMbps = (r.effectiveBitrateBps / 1_000_000).toFixed(1);
    const maxMbps = (r.hostMaxBitrateBps / 1_000_000).toFixed(1);
    hBr.textContent = `${effMbps} / ${maxMbps} Mbps`;
    header.append(hTitle, hBr);
    pop.appendChild(header);

    const sub = document.createElement("div");
    sub.className = "sse-rpop-sub";
    sub.textContent = r.uploadBudgetMbps > 0
        ? `Orden de eficacia · Límite subida: ${r.uploadBudgetMbps} Mbps · Swarm descarga al host`
        : "Ordenado de más a menos efectivo · Bitrate dinámico según situación";
    pop.appendChild(sub);

    const irohD = r.irohDirect ?? 0;
    const irohR = r.irohRelay ?? 0;
    const tiers: Array<{
        rank: number;
        label: string;
        desc: string;
        state: "active" | "ready" | "off";
        badge: string;
    }> = [
        {
            rank: 1,
            label: "iroh P2P Directo (QUIC)",
            desc: "Método principal plugin a plugin · hole-punch + pacing",
            state: irohD > 0 ? "active" : r.irohEnabled ? "ready" : "off",
            badge: irohD > 0 ? `${irohD} viendo` : r.irohEnabled ? "Principal" : "Iniciando"
        },
        {
            rank: 2,
            label: "WebRTC Directo (str0m)",
            desc: "Compatible con navegadores sin plugin",
            state: r.direct > 0 ? "active" : "ready",
            badge: r.direct > 0 ? `${r.direct} viendo` : "Disponible"
        },
        {
            rank: 3,
            label: "Puente P2P (Swarm)",
            desc: "Un espectador sano reenvía a otros (0 subida extra)",
            state: r.swarm > 0 || r.bridges.length > 0 ? "active" : "ready",
            badge: r.swarm > 0
                ? `${r.swarm} viendo`
                : r.bridges.length > 0
                    ? `${r.bridges.length} puente`
                    : "Automático"
        },
        {
            rank: 4,
            label: "TURN UDP propio",
            desc: "Atraviesa CGNAT manteniendo UDP",
            state: r.turn > 0 ? "active" : r.turnConfigured ? "ready" : "off",
            badge: r.turn > 0 ? `${r.turn} viendo` : r.turnConfigured ? "Disponible" : "No config."
        },
        {
            rank: 5,
            label: "Relay iroh (QUIC)",
            desc: "Respaldo automático si el hole-punch iroh falla",
            state: irohR > 0 ? "active" : r.irohEnabled ? "ready" : "off",
            badge: irohR > 0 ? `${irohR} viendo` : r.irohEnabled ? "Automático" : "Iniciando"
        },
        {
            rank: 6,
            label: "Relay Cloudflare / SSH",
            desc: "Túnel HTTPS/WSS para navegador (ajuste dinámico)",
            state: (r.relayCf + r.relaySsh) > 0 ? "active" : r.tunnelProvider !== "none" ? "ready" : "off",
            badge: r.relayCf > 0
                ? `CF (${r.relayCf})`
                : r.relaySsh > 0
                    ? `SSH (${r.relaySsh})`
                    : r.tunnelProvider === "cloudflare"
                        ? "CF listo"
                        : r.tunnelProvider === "localhost.run"
                            ? "SSH listo"
                            : state.tunnelError && /429/i.test(state.tunnelError)
                                ? "Límite 429"
                                : "Respaldo"
        }
    ];

    const list = document.createElement("div");
    list.className = "sse-rpop-list";
    for (const t of tiers) {
        const row = document.createElement("div");
        row.className = `sse-rpop-row ${t.state}`;

        const left = document.createElement("div");
        left.className = "sse-rpop-row-left";
        const dot = document.createElement("span");
        dot.className = `sse-rpop-dot ${t.state}`;
        const textWrap = document.createElement("div");
        textWrap.className = "sse-rpop-row-text";
        const nameEl = document.createElement("div");
        nameEl.className = "sse-rpop-row-name";
        nameEl.textContent = `${t.rank}. ${t.label}`;
        const descEl = document.createElement("div");
        descEl.className = "sse-rpop-row-desc";
        descEl.textContent = t.desc;
        textWrap.append(nameEl, descEl);
        left.append(dot, textWrap);

        const badgeEl = document.createElement("span");
        badgeEl.className = `sse-rpop-badge ${t.state}`;
        badgeEl.textContent = t.badge;

        row.append(left, badgeEl);
        list.appendChild(row);
    }
    pop.appendChild(list);

    if (r.qualityCapReason || state.tunnelError) {
        const note = document.createElement("div");
        note.className = `sse-rpop-note${state.tunnelError && !r.qualityCapReason ? " error" : ""}`;
        note.textContent = r.qualityCapReason
            ? `Ajuste dinámico activo: ${r.qualityCapReason}`
            : String(state.tunnelError || "");
        pop.appendChild(note);
    }

    const viewersTitle = document.createElement("div");
    viewersTitle.className = "sse-rpop-section";
    viewersTitle.textContent = `Espectadores (${r.viewers.length})`;
    pop.appendChild(viewersTitle);

    if (r.viewers.length === 0) {
        const empty = document.createElement("div");
        empty.className = "sse-rpop-empty";
        empty.textContent = "Aún no hay espectadores conectados.";
        pop.appendChild(empty);
    } else {
        const vList = document.createElement("div");
        vList.className = "sse-rpop-viewers";
        for (const v of r.viewers) {
            const vr = document.createElement("div");
            vr.className = "sse-rpop-viewer";
            const vn = document.createElement("span");
            vn.className = "sse-rpop-viewer-name";
            vn.textContent = v.parentName ? `${v.name} (vía ${v.parentName})` : v.name;
            const vm = document.createElement("span");
            vm.className = "sse-rpop-viewer-meta";
            const rttPart = v.rttMs != null && v.rttMs > 0 ? ` · ${Math.round(v.rttMs)} ms` : "";
            const lossPart = v.lossPct && v.lossPct > 0.2 ? ` · ${v.lossPct.toFixed(1)}%` : "";
            const bridgeTag = v.childrenCount > 0 ? ` · Puente ×${v.childrenCount}` : "";
            vm.textContent = `${formatModeLabel(v.mode)} · ${formatNatTierLabel(v.natTier)}${bridgeTag}${rttPart}${lossPart}`;
            vr.append(vn, vm);
            vList.appendChild(vr);
        }
        pop.appendChild(vList);
    }
}

function toggleRoutingInfoPopover(anchor: HTMLElement) {
    if (overlayInfoPopEl) {
        closeRoutingInfoPopover();
        return;
    }
    if (!activeShare) return;
    closeActiveMenu();

    const pop = document.createElement("div");
    pop.className = "sse-routing-pop";
    pop.addEventListener("mousedown", e => e.stopPropagation());
    pop.addEventListener("click", e => e.stopPropagation());
    renderRoutingInfoPopover(pop, activeShare);
    document.body.appendChild(pop);

    const rect = anchor.getBoundingClientRect();
    const popW = 356;
    const popH = Math.min(460, pop.offsetHeight || 380);
    const left = Math.max(12, Math.min(window.innerWidth - popW - 12, rect.right - popW));
    const top = rect.top > popH + 16 ? rect.top - popH - 10 : Math.min(window.innerHeight - popH - 12, rect.bottom + 10);
    pop.style.left = `${left}px`;
    pop.style.top = `${top}px`;

    overlayInfoPopEl = pop;
    overlayInfoBtnEl?.classList.add("active");
    overlayRoot?.classList.add("menu-open");

    const onOutside = (ev: MouseEvent) => {
        const target = ev.target as Node;
        if (!pop.contains(target) && !anchor.contains(target) && !overlayInfoBtnEl?.contains(target) && !overlayRoutingEl?.contains(target)) {
            closeRoutingInfoPopover();
        }
    };
    const onKey = (ev: KeyboardEvent) => {
        if (ev.key === "Escape") closeRoutingInfoPopover();
    };
    window.setTimeout(() => {
        window.addEventListener("mousedown", onOutside, true);
        window.addEventListener("keydown", onKey, true);
    }, 0);
    routingInfoCleanup = () => {
        window.removeEventListener("mousedown", onOutside, true);
        window.removeEventListener("keydown", onKey, true);
    };
}

function updateOverlayStats() {
    if (!activeShare) return;
    const st = activeShare.stats;
    if (overlayResFpsEl) {
        overlayResFpsEl.textContent = activeShare.starting
            ? "Iniciando…"
            : activeShare.preparingLink
                ? "Preparando enlace público…"
                : resolveViewerResFpsLabel(st);
    }
    const routing = getEffectiveRoutingSummary(activeShare);
    if (overlayRoutingEl) {
        const badge = formatShortRouteBadge(routing, activeShare.starting);
        overlayRoutingEl.textContent = badge.text;
        overlayRoutingEl.className = `sse-pip-route-pill ${badge.tone}`;
        overlayRoutingEl.title = "Ver detalles y orden de tipos de conexión";
    }
    if (overlayInfoPopEl) {
        renderRoutingInfoPopover(overlayInfoPopEl, activeShare);
    }
    if (overlayViewersCountEl) {
        const count = Math.max(0, st?.viewers ?? 0);
        overlayViewersCountEl.textContent = String(count);
    }
    if (overlayViewersPopEl) {
        const names = (st?.viewerNames || []).filter(Boolean);
        const count = Math.max(0, st?.viewers ?? names.length);
        overlayViewersPopEl.innerHTML = "";
        const title = document.createElement("div");
        title.className = "sse-pip-viewers-pop-title";
        title.textContent = `Espectadores (${count})`;
        overlayViewersPopEl.appendChild(title);
        if (count === 0) {
            const empty = document.createElement("div");
            empty.className = "sse-pip-viewers-pop-empty";
            empty.textContent = "Sin espectadores todavía";
            overlayViewersPopEl.appendChild(empty);
        } else if (names.length > 0) {
            for (const n of names) {
                const item = document.createElement("div");
                item.className = "sse-pip-viewers-pop-item";
                item.textContent = n;
                overlayViewersPopEl.appendChild(item);
            }
        } else {
            const item = document.createElement("div");
            item.className = "sse-pip-viewers-pop-item";
            item.textContent = `${count} conectado${count === 1 ? "" : "s"}`;
            overlayViewersPopEl.appendChild(item);
        }
    }
    if (overlayWarnEl) {
        let warnText = "";
        let warnTitle = "";
        let isError = false;
        const localOnly = Boolean(activeShare.room?.watchUrl && isLocalOnlyUrl(activeShare.room.watchUrl));
        if (!activeShare.starting && activeShare.tunnelError && !activeShare.preparingLink && localOnly) {
            const err = activeShare.tunnelError;
            isError = true;
            if (/429|limit[oó]/i.test(err)) {
                warnText = "Límite Cloudflare (429)";
            } else if (/cloudflared/i.test(err)) {
                warnText = "Error de cloudflared";
            } else if (/dns/i.test(err)) {
                warnText = "Error DNS del túnel";
            } else if (/tard[oó]|tiempo/i.test(err)) {
                warnText = "Túnel agotó el tiempo";
            } else {
                warnText = "Túnel público falló";
            }
            warnTitle = `${err} Pulsa el botón de enviar en la vista previa para reintentar.`;
        } else if (!activeShare.starting && st) {
            const isCpuFallback = Boolean(
                (!activeShare.nativeGpuMode) ||
                (st.encoder && /openh264|libvpx|libaom|software|\bsw\b|\(cpu\)/i.test(st.encoder))
            );
            if (isCpuFallback) {
                warnText = `Fallback CPU (${st.codec || "SW"})`;
                warnTitle = "La codificación por GPU no está activa; usando CPU (mayor consumo).";
            } else if (st.qualityCapReason || routing.qualityCapReason) {
                const reason = st.qualityCapReason || routing.qualityCapReason || "";
                const effMbps = (routing.effectiveBitrateBps / 1_000_000).toFixed(1);
                warnText = `Bitrate dinámico: ${effMbps} Mbps`;
                warnTitle = reason;
            } else if (st.qualityLimit && st.qualityLimit !== "none") {
                warnText = `Limitado: ${st.qualityLimit}`;
                warnTitle = `La transmisión está limitada por: ${st.qualityLimit}`;
            } else if (st.fps > 0 && st.fps < configToProfile(currentConfig).fps * 0.72) {
                warnText = `Rendimiento bajo (${st.fps} FPS)`;
                warnTitle = "Los FPS reales están por debajo del objetivo configurado.";
            }
        }
        overlayWarnEl.textContent = warnText;
        overlayWarnEl.title = warnTitle;
        overlayWarnEl.classList.toggle("visible", Boolean(warnText));
        overlayWarnEl.classList.toggle("error", Boolean(warnText && isError));
    }
    if (overlayStatsEl) {
        overlayStatsEl.style.display = "none";
    }
    updateOverlaySendBtnState();
    updateRichPresence(activeShare);
}

function updateOverlaySendBtnState() {
    if (!overlaySendBtnEl) return;
    const st = activeShare;
    const isPending = Boolean(st?.pendingChatSend && st?.preparingLink);
    const isFlash = Boolean(st?.inviteSentFlash);
    const isPreparing = Boolean(st?.preparingLink);
    const hasErr = Boolean(st?.tunnelError && !isPreparing && (!st?.room?.watchUrl || isLocalOnlyUrl(st.room.watchUrl)));
    overlaySendBtnEl.classList.toggle("pending", isPending);
    overlaySendBtnEl.classList.toggle("sent", isFlash);
    overlaySendBtnEl.classList.toggle("error", hasErr);
    overlaySendBtnEl.innerHTML = isFlash ? CHECK_ICON_SVG : SEND_CHAT_SVG;
    overlaySendBtnEl.title = isPending
        ? "Se enviará la tarjeta al chat en cuanto el túnel esté listo…"
        : isFlash
            ? "Tarjeta enviada al chat"
            : hasErr
                ? `${st!.tunnelError} (clic para reintentar)`
                : isPreparing
                    ? "Enviar tarjeta al chat (se enviará al estar listo el enlace público)"
                    : "Enviar tarjeta al chat de la llamada";
}

async function sendCurrentInviteToChat(targetState?: ActiveShareState, overrideChannelId?: string | null): Promise<void> {
    const st = targetState || activeShare;
    if (!st || activeShare !== st) return;
    if (st.starting || !st.room) {
        showToast("Espera un instante a que inicie la transmisión.");
        return;
    }

    const channelId = overrideChannelId || st.voiceChannelId || getCurrentChannel()?.id || null;
    if (!channelId) {
        showToast("Únete a una llamada o abre un canal de chat para enviar la tarjeta.");
        return;
    }

    const customWatchBase = String(settings.store.customWatchBaseUrl || "").trim();
    const preferTunnel = Boolean(settings.store.autoTunnel) && !customWatchBase && !String(settings.store.customSignalingUrl || "").trim();
    if (preferTunnel && isLocalOnlyUrl(st.room.watchUrl)) {
        const native = getNative();
        // If we are actively polling a live tunnel startup, just queue the send cleanly
        if (st.preparingLink && st.tunnelWaitTimer != null) {
            st.pendingChatSend = true;
            st.pendingChatChannelId = channelId;
            updateOverlaySendBtnState();
            showToast("Preparando enlace público… la tarjeta se enviará al chat en cuanto esté listo.");
            return;
        }
        // Check live tunnel status / kick off a fresh attempt if cooldown expired (never get stuck!)
        if (typeof native?.prewarmTunnel === "function") {
            try {
                const pw = await native.prewarmTunnel();
                if (activeShare !== st) return;
                const tun = pw?.tunnel;
                if (tun?.publicUrl && !isLocalOnlyUrl(tun.publicUrl)) {
                    const stRes = typeof native.getRoomStatus === "function" ? await native.getRoomStatus() : null;
                    if (stRes?.room?.watchUrl && !isLocalOnlyUrl(stRes.room.watchUrl)) {
                        st.room = stRes.room;
                        st.tunnelError = null;
                        st.preparingLink = false;
                        updateOverlaySendBtnState();
                        // Fall through to send immediately below!
                    }
                } else if (tun?.error && !tun.starting) {
                    st.tunnelError = tun.error;
                    st.preparingLink = false;
                    st.pendingChatSend = false;
                    st.pendingChatChannelId = null;
                    updateOverlaySendBtnState();
                    showToast(tun.error);
                    return;
                } else {
                    st.tunnelError = null;
                    st.pendingChatSend = true;
                    st.pendingChatChannelId = channelId;
                    const linkLabel = st.source?.kind === "screen"
                        ? `Ver pantalla de ${st.hostName}`
                        : `Ver ${st.sourceTitle}`;
                    void publishInviteOrWaitForTunnel(
                        st,
                        startSeq,
                        channelId,
                        linkLabel,
                        true,
                        st.nativeGpuMode ? "En vivo • NVENC GPU" : "En vivo"
                    );
                    showToast("Reintentando túnel público… la tarjeta se enviará cuando esté listo.");
                    return;
                }
            } catch {}
        }
        if (!st.room) return;
        if (isLocalOnlyUrl(st.room.watchUrl)) {
            const msg = st.tunnelError || "No se pudo obtener un enlace público (túnel no disponible).";
            showToast(msg);
            return;
        }
    }

    if (!st.room) return;
    const linkLabel = st.source?.kind === "screen"
        ? `Ver pantalla de ${st.hostName}`
        : `Ver ${st.sourceTitle}`;
    const ok = await postFormattedInvite(channelId, linkLabel, st.room.watchUrl);
    if (activeShare !== st) return;
    st.pendingChatSend = false;
    st.pendingChatChannelId = null;
    if (!ok) {
        updateOverlaySendBtnState();
        showToast("No se pudo enviar la tarjeta al chat.");
        return;
    }
    st.inviteSentFlash = true;
    updateOverlaySendBtnState();
    showToast("Tarjeta enviada al chat");
    if (st.inviteFlashTimer != null) window.clearTimeout(st.inviteFlashTimer);
    st.inviteFlashTimer = window.setTimeout(() => {
        if (activeShare === st) {
            st.inviteFlashTimer = null;
            if (st.inviteSentFlash) {
                st.inviteSentFlash = false;
                updateOverlaySendBtnState();
            }
        }
    }, 2200);
}

function applyPipGeometry(el: HTMLElement) {
    pipWidth = Math.max(240, Math.min(window.innerWidth - 24, pipWidth));
    const pipHeight = Math.round((pipWidth * 9) / 16);
    pipLeft = Math.max(8, Math.min(window.innerWidth - pipWidth - 8, pipLeft));
    pipTop = Math.max(8, Math.min(window.innerHeight - pipHeight - 8, pipTop));
    el.style.width = `${pipWidth}px`;
    el.style.left = `${pipLeft}px`;
    el.style.top = `${pipTop}px`;
}

function returnToVoiceCall() {
    if (!activeShare?.channelPath) return;
    try {
        window.history.pushState(null, "", activeShare.channelPath);
        window.dispatchEvent(new PopStateEvent("popstate"));
    } catch {}
}

/**
 * Watches the live video capture track for stalls (e.g. emulator entering exclusive fullscreen or DXGI reset)
 * and hot-swaps a fresh capture track via RTCRtpSender.replaceTrack without dropping the room or leaking tracks.
 */
function startCaptureWatchdog(state: ActiveShareState) {
    if (state.watchdogTimer !== null) window.clearInterval(state.watchdogTimer);
    let lastFrameTime = performance.now();
    let lastVideoTime = -1;
    let stallCount = 0;
    let mutedCount = 0;

    state.watchdogTimer = window.setInterval(async () => {
        if (activeShare !== state || state.recovering || state.nativeGpuMode || !state.stream || !state.hostSession) return;
        const vTrack = state.stream.getVideoTracks()[0];
        const trackEnded = !vTrack || vTrack.readyState !== "live";
        if (vTrack?.muted) {
            mutedCount++;
        } else {
            mutedCount = 0;
        }
        // Only treat muted as fatal if it persists >= 2 ticks (~3s), avoiding transient swaps during connection
        const trackMutedStuck = mutedCount >= 2;

        let stalled = false;
        if (overlayVideoEl && document.hasFocus() && document.visibilityState === "visible" && !overlayVideoEl.paused) {
            const cur = overlayVideoEl.currentTime;
            if (cur !== lastVideoTime) {
                lastVideoTime = cur;
                lastFrameTime = performance.now();
                stallCount = 0;
            } else if (performance.now() - lastFrameTime > 3200) {
                stalled = true;
            }
        }

        if (trackEnded || trackMutedStuck || stalled) {
            stallCount++;
            if (stallCount < 2 && !trackEnded) return;
            state.recovering = true;
            try {
                const profile = configToProfile(currentConfig);
                const freshStream = await acquireCaptureStream(state.source, profile, state.deviceId);
                const newTrack = freshStream.getVideoTracks()[0];
                if (newTrack && activeShare === state && state.stream && state.hostSession) {
                    const oldTrack = state.stream.getVideoTracks()[0];
                    await state.hostSession.replaceVideoTrack(newTrack);
                    if (oldTrack) {
                        state.stream.removeTrack(oldTrack);
                        try { oldTrack.stop(); } catch {}
                    }
                    state.stream.addTrack(newTrack);
                    if (overlayVideoEl) {
                        overlayVideoEl.srcObject = state.stream;
                        if (document.hasFocus()) overlayVideoEl.play().catch(() => {});
                    }
                    lastFrameTime = performance.now();
                    stallCount = 0;
                    mutedCount = 0;
                    console.log("[ScreenShareEnhanced] Captura recuperada en caliente (sin cortar sala).");
                }
            } catch (err) {
                console.warn("[ScreenShareEnhanced] Reintento de captura falló:", err);
            } finally {
                state.recovering = false;
            }
        }
    }, 1500);
}

/* === Minimalist Native-Style Floating Preview === */
function mountOverlay() {
    unmountOverlay();
    if (!activeShare) return;

    const root = document.createElement("div");
    root.className = `sse-pip${activeShare.starting ? " loading" : ""}`;
    root.id = "sse-overlay-root";
    applyPipGeometry(root);

    const mediaWrap = document.createElement("div");
    mediaWrap.className = "sse-pip-media";

    let mediaEl: HTMLElement;
    let videoRef: HTMLVideoElement | null = null;
    let startLivePreview: (() => void) | null = null;
    let stopLivePreview: (() => void) | null = null;
    if (activeShare.stream) {
        const video = document.createElement("video");
        video.className = "sse-pip-video";
        video.muted = true;
        video.autoplay = true;
        video.playsInline = true;
        video.srcObject = activeShare.stream;
        video.play().catch(() => {});
        overlayVideoEl = video;
        videoRef = video;
        mediaEl = video;
    } else if (activeShare.nativeGpuMode && activeShare.daemonInfo && "VideoDecoder" in window) {
        // Live zero-encode hardware-decoded WebCodecs preview straight from localhost daemon!
        // Reuses NVENC H.264 bytes already produced and auto-closes whenever Discord loses focus (0% CPU).
        const wrap = document.createElement("div");
        wrap.className = "sse-pip-video";
        wrap.style.position = "relative";
        const poster = document.createElement("img");
        poster.className = "sse-pip-video";
        poster.style.objectFit = "cover";
        poster.alt = activeShare.sourceTitle;
        if (activeShare.previewThumbUrl) poster.src = activeShare.previewThumbUrl;
        const canvas = document.createElement("canvas");
        canvas.className = "sse-pip-video";
        canvas.style.position = "absolute";
        canvas.style.inset = "0";
        canvas.style.objectFit = "contain";
        canvas.style.background = "#000";
        canvas.style.display = "none";
        const ctx = canvas.getContext("2d");
        wrap.append(poster, canvas);
        overlayVideoEl = null;
        mediaEl = wrap;

        const dInfo = activeShare.daemonInfo;
        let previewWs: WebSocket | null = null;
        let previewDec: any = null;
        let firstFrame = false;

        const findSps = (u8: Uint8Array): string => {
            for (let i = 0; i + 7 < u8.length; i++) {
                let sc = 0;
                if (u8[i] === 0 && u8[i + 1] === 0 && u8[i + 2] === 1) sc = 3;
                else if (u8[i] === 0 && u8[i + 1] === 0 && u8[i + 2] === 0 && u8[i + 3] === 1) sc = 4;
                if (sc > 0 && (u8[i + sc] & 0x1F) === 7 && i + sc + 3 < u8.length) {
                    const hx = (b: number) => b.toString(16).padStart(2, "0");
                    return `avc1.${hx(u8[i + sc + 1])}${hx(u8[i + sc + 2])}${hx(u8[i + sc + 3])}`;
                }
            }
            return "avc1.4d0032";
        };

        stopLivePreview = () => {
            if (previewWs) {
                try { previewWs.close(); } catch {}
                previewWs = null;
            }
            if (previewDec) {
                try { if (previewDec.state !== "closed") previewDec.close(); } catch {}
                previewDec = null;
            }
        };

        startLivePreview = () => {
            if (previewWs || !root.isConnected) return;
            const url = `ws://127.0.0.1:${dInfo.controlPort}/api/stream/preview-ws?token=${encodeURIComponent(dInfo.token)}`;
            const ws = new WebSocket(url);
            ws.binaryType = "arraybuffer";
            previewWs = ws;
            ws.onmessage = ev => {
                if (!(ev.data instanceof ArrayBuffer) || previewWs !== ws) return;
                const u8 = new Uint8Array(ev.data);
                if (u8.byteLength < 10) return;
                const isKey = (u8[0] & 1) === 1;
                const ptsUs = Number(new DataView(ev.data).getBigUint64(1, true));
                const payload = u8.subarray(9);
                if (!previewDec || previewDec.state === "closed") {
                    if (!isKey) return;
                    const codec = findSps(payload);
                    const WD = (window as any).VideoDecoder;
                    previewDec = new WD({
                        output: (frame: any) => {
                            const fw = frame.displayWidth || frame.codedWidth || 0;
                            const fh = frame.displayHeight || frame.codedHeight || 0;
                            if (fw > 0 && fh > 0 && (canvas.width !== fw || canvas.height !== fh)) {
                                canvas.width = fw;
                                canvas.height = fh;
                            }
                            if (ctx && fw > 0 && fh > 0) {
                                ctx.drawImage(frame, 0, 0, fw, fh);
                            }
                            frame.close();
                            if (!firstFrame) {
                                firstFrame = true;
                                canvas.style.display = "block";
                                poster.style.display = "none";
                            }
                        },
                        error: () => {
                            try { if (previewDec && previewDec.state !== "closed") previewDec.close(); } catch {}
                            previewDec = null;
                        }
                    });
                    try {
                        previewDec.configure({ codec, optimizeForLatency: true, hardwareAcceleration: "prefer-hardware" });
                    } catch {
                        try { previewDec.configure({ codec, optimizeForLatency: true }); } catch {
                            stopLivePreview?.();
                            return;
                        }
                    }
                }
                try {
                    const Chunk = (window as any).EncodedVideoChunk;
                    previewDec.decode(new Chunk({ type: isKey ? "key" : "delta", timestamp: ptsUs, data: payload }));
                } catch {}
            };
            ws.onclose = () => { if (previewWs === ws) previewWs = null; };
            ws.onerror = () => { if (previewWs === ws) { try { ws.close(); } catch {} previewWs = null; } };
        };
        nativePreviewCleanup = stopLivePreview;
    } else {
        const preview = document.createElement("img");
        preview.className = "sse-pip-video";
        preview.style.objectFit = "cover";
        preview.alt = activeShare.sourceTitle;
        if (activeShare.previewThumbUrl) preview.src = activeShare.previewThumbUrl;
        overlayVideoEl = null;
        mediaEl = preview;
    }

    const pausedOverlay = document.createElement("div");
    pausedOverlay.className = "sse-pip-paused";
    pausedOverlay.innerHTML = `<strong>¡Tu transmisión sigue en curso!</strong><span>Hemos pausado la vista previa para ahorrarte recursos.</span>`;

    const loadingOverlay = document.createElement("div");
    loadingOverlay.className = "sse-pip-loading";
    loadingOverlay.innerHTML = `<div class="sse-pip-spinner"></div><span>Iniciando transmisión…</span>`;

    mediaWrap.append(mediaEl, pausedOverlay, loadingOverlay);

    // Top-center stylized yellow warning pill (CPU fallback / performance / limit alerts)
    const topCenter = document.createElement("div");
    topCenter.className = "sse-pip-top-center";
    const warnPill = document.createElement("div");
    warnPill.className = "sse-pip-warn-pill";
    overlayWarnEl = warnPill;
    topCenter.appendChild(warnPill);

    const topBar = document.createElement("div");
    topBar.className = "sse-pip-top";
    const backBtn = document.createElement("button");
    backBtn.type = "button";
    backBtn.className = "sse-pip-back";
    backBtn.innerHTML = `← <span>${activeShare.channelName || "Llamada"}</span>`;
    backBtn.onclick = e => {
        e.stopPropagation();
        returnToVoiceCall();
    };

    const topRight = document.createElement("div");
    topRight.className = "sse-pip-top-right";
    overlayStatsEl = null;

    const viewersBadge = document.createElement("div");
    viewersBadge.className = "sse-pip-viewers";
    viewersBadge.innerHTML = `${EYE_ICON_SVG}<span class="sse-pip-viewers-count">0</span>`;
    const viewersPop = document.createElement("div");
    viewersPop.className = "sse-pip-viewers-pop";
    viewersBadge.appendChild(viewersPop);
    overlayViewersCountEl = viewersBadge.querySelector(".sse-pip-viewers-count");
    overlayViewersPopEl = viewersPop;

    topRight.append(viewersBadge);
    topBar.append(backBtn, topRight);

    const bottomBar = document.createElement("div");
    bottomBar.className = "sse-pip-bottom";
    const metaWrap = document.createElement("div");
    metaWrap.className = "sse-pip-meta";
    const resFpsLabel = document.createElement("span");
    resFpsLabel.className = "sse-pip-label";
    resFpsLabel.textContent = activeShare.starting ? "Iniciando…" : resolveViewerResFpsLabel(activeShare.stats);
    overlayResFpsEl = resFpsLabel;

    const routePill = document.createElement("button");
    routePill.type = "button";
    routePill.className = "sse-pip-route-pill idle";
    routePill.textContent = activeShare.starting ? "Iniciando" : "Listo • P2P";
    routePill.title = "Ver detalles y orden de tipos de conexión";
    routePill.onclick = e => {
        e.stopPropagation();
        toggleRoutingInfoPopover(routePill);
    };
    overlayRoutingEl = routePill;
    metaWrap.append(resFpsLabel, routePill);

    const actions = document.createElement("div");
    actions.className = "sse-pip-actions";

    const infoBtn = document.createElement("button");
    infoBtn.type = "button";
    infoBtn.className = "sse-pip-action-btn";
    infoBtn.title = "Tipos de conexión y estado del enrutamiento";
    infoBtn.innerHTML = INFO_ICON_SVG;
    infoBtn.onclick = e => {
        e.stopPropagation();
        toggleRoutingInfoPopover(infoBtn);
    };
    overlayInfoBtnEl = infoBtn;

    const sendBtn = document.createElement("button");
    sendBtn.type = "button";
    sendBtn.className = "sse-pip-action-btn";
    sendBtn.title = "Enviar tarjeta al chat de la llamada";
    sendBtn.innerHTML = SEND_CHAT_SVG;
    sendBtn.onclick = e => {
        e.stopPropagation();
        void sendCurrentInviteToChat();
    };
    overlaySendBtnEl = sendBtn;

    const gearBtn = document.createElement("button");
    gearBtn.type = "button";
    gearBtn.className = "sse-pip-action-btn";
    gearBtn.title = "Configuración rápida";
    gearBtn.innerHTML = GEAR_ICON_SVG;
    gearBtn.onclick = e => {
        e.stopPropagation();
        closeRoutingInfoPopover();
        openSettingsMenu(gearBtn, applyLiveConfigToActiveShare, {
            watchUrl: activeShare?.room?.watchUrl,
            localWatchUrl: buildLocalWatchUrl(activeShare?.room)
        });
    };

    const stopBtn = document.createElement("button");
    stopBtn.type = "button";
    stopBtn.className = "sse-pip-action-btn stop";
    stopBtn.title = "Dejar de compartir";
    stopBtn.innerHTML = STOP_SCREEN_SVG;
    stopBtn.onclick = e => {
        e.stopPropagation();
        void stopActiveShare();
    };

    actions.append(infoBtn, sendBtn, gearBtn, stopBtn);
    bottomBar.append(metaWrap, actions);

    for (const corner of ["nw", "ne", "sw", "se"] as const) {
        const handle = document.createElement("div");
        handle.className = `sse-resize-handle ${corner}`;
        handle.addEventListener("mousedown", ev => {
            if (ev.button !== 0) return;
            ev.preventDefault();
            ev.stopPropagation();
            root.classList.add("resizing");
            const startX = ev.clientX;
            const startW = pipWidth;
            const startRight = pipLeft + pipWidth;
            const startBottom = pipTop + Math.round((pipWidth * 9) / 16);

            const onMove = (me: MouseEvent) => {
                const dx = me.clientX - startX;
                const nextW = corner === "ne" || corner === "se" ? startW + dx : startW - dx;
                pipWidth = Math.max(240, Math.min(window.innerWidth - 24, nextW));
                const nextH = Math.round((pipWidth * 9) / 16);
                if (corner === "nw" || corner === "sw") pipLeft = startRight - pipWidth;
                if (corner === "nw" || corner === "ne") pipTop = startBottom - nextH;
                applyPipGeometry(root);
            };
            const onUp = () => {
                root.classList.remove("resizing");
                window.removeEventListener("mousemove", onMove, true);
                window.removeEventListener("mouseup", onUp, true);
            };
            window.addEventListener("mousemove", onMove, true);
            window.addEventListener("mouseup", onUp, true);
        });
        root.appendChild(handle);
    }

    root.addEventListener("contextmenu", ev => ev.preventDefault());
    root.addEventListener("mousedown", ev => {
        if ((ev.target as HTMLElement).closest("button")) return;
        ev.preventDefault();
        const isRight = ev.button === 2;
        const startX = ev.clientX;
        const startY = ev.clientY;
        const startLeft = pipLeft;
        const startTop = pipTop;
        const startW = pipWidth;
        root.classList.add(isRight ? "resizing" : "dragging");

        const onMove = (me: MouseEvent) => {
            if (isRight) {
                pipWidth = startW + (me.clientX - startX);
            } else {
                pipLeft = startLeft + (me.clientX - startX);
                pipTop = startTop + (me.clientY - startY);
            }
            applyPipGeometry(root);
        };
        const onUp = () => {
            root.classList.remove("dragging", "resizing");
            window.removeEventListener("mousemove", onMove, true);
            window.removeEventListener("mouseup", onUp, true);
        };
        window.addEventListener("mousemove", onMove, true);
        window.addEventListener("mouseup", onUp, true);
    });

    root.addEventListener("dblclick", ev => {
        if ((ev.target as HTMLElement).closest("button")) return;
        returnToVoiceCall();
    });

    const syncFocusState = () => {
        const focused = document.hasFocus() && document.visibilityState === "visible";
        root.classList.toggle("paused", !focused);
        if (videoRef) {
            if (focused) {
                videoRef.play().catch(() => {});
            } else {
                videoRef.pause();
            }
        }
        if (startLivePreview && stopLivePreview) {
            if (focused) startLivePreview();
            else stopLivePreview();
        }
    };
    window.addEventListener("focus", syncFocusState);
    window.addEventListener("blur", syncFocusState);
    document.addEventListener("visibilitychange", syncFocusState);
    focusCleanup = () => {
        window.removeEventListener("focus", syncFocusState);
        window.removeEventListener("blur", syncFocusState);
        document.removeEventListener("visibilitychange", syncFocusState);
    };

    root.append(mediaWrap, topCenter, topBar, bottomBar);
    document.body.appendChild(root);
    overlayRoot = root;
    syncFocusState();
    updateOverlayStats();
}

function unmountOverlay() {
    closeActiveMenu();
    closeRoutingInfoPopover();
    if (nativePreviewCleanup) {
        nativePreviewCleanup();
        nativePreviewCleanup = null;
    }
    if (focusCleanup) {
        focusCleanup();
        focusCleanup = null;
    }
    if (overlayVideoEl) {
        try { overlayVideoEl.srcObject = null; } catch {}
        overlayVideoEl = null;
    }
    overlayStatsEl = null;
    overlayResFpsEl = null;
    overlayViewersCountEl = null;
    overlayViewersPopEl = null;
    overlayWarnEl = null;
    overlaySendBtnEl = null;
    overlayRoutingEl = null;
    overlayInfoBtnEl = null;
    overlayInfoPopEl = null;
    if (overlayRoot) {
        overlayRoot.remove();
        overlayRoot = null;
    }
}

async function stopActiveShare(opts?: { rotateTunnel?: boolean }): Promise<void> {
    startSeq++;
    const prev = activeShare;
    activeShare = null;
    clearRichPresence();
    syncVoiceCallButtonLiveState();

    if (prev) {
        if (prev.inviteFlashTimer != null) {
            window.clearTimeout(prev.inviteFlashTimer);
            prev.inviteFlashTimer = null;
        }
        if (prev.tunnelWaitTimer != null) {
            window.clearInterval(prev.tunnelWaitTimer);
            prev.tunnelWaitTimer = null;
        }
        if (prev.watchdogTimer !== null) {
            window.clearInterval(prev.watchdogTimer);
            prev.watchdogTimer = null;
        }
        if (prev.nativeStatsTimer !== null) {
            window.clearInterval(prev.nativeStatsTimer);
            prev.nativeStatsTimer = null;
        }
        try { prev.hostSession?.stop(); } catch {}
        try { prev.wasapiHandle?.close(); } catch {}
        if (prev.stream) {
            for (const t of prev.stream.getTracks()) {
                try { t.stop(); } catch {}
            }
        }
    }

    unmountOverlay();
    clearCallTileShareWidgets();
    await deleteInviteMessages();

    const native = getNative();
    if (native) {
        try { await native.stopNativeStream?.(); } catch {}
        try { await native.stopAudioLoopback(); } catch {}
        try { await native.closeRoom({ rotateTunnel: opts?.rotateTunnel ?? false }); } catch {}
    }
}

async function publishInviteOrWaitForTunnel(
    state: ActiveShareState,
    mySeq: number,
    channelId: string | null,
    linkLabel: string,
    preferTunnel: boolean,
    liveStatus: string
): Promise<void> {
    const room = state.room;
    if (!room) return;

    const deliverIfRequested = async (finalUrl: string, failMsg?: string | null) => {
        if (startSeq !== mySeq || activeShare !== state) return;
        const targetChannel = state.pendingChatChannelId || channelId;
        if (!state.pendingChatSend || !targetChannel) return;

        if (failMsg) {
            state.pendingChatSend = false;
            state.pendingChatChannelId = null;
            updateOverlaySendBtnState();
            showToast(failMsg);
            return;
        }

        const ok = await postFormattedInvite(targetChannel, linkLabel, finalUrl);
        if (activeShare !== state) return;
        state.pendingChatSend = false;
        state.pendingChatChannelId = null;
        if (!ok) {
            updateOverlaySendBtnState();
            showToast("No se pudo enviar la tarjeta al chat.");
            return;
        }
        state.inviteSentFlash = true;
        updateOverlaySendBtnState();
        showToast("Tarjeta enviada al chat");
        if (state.inviteFlashTimer != null) window.clearTimeout(state.inviteFlashTimer);
        state.inviteFlashTimer = window.setTimeout(() => {
            if (activeShare === state) {
                state.inviteFlashTimer = null;
                if (state.inviteSentFlash) {
                    state.inviteSentFlash = false;
                    updateOverlaySendBtnState();
                }
            }
        }, 2200);
    };

    if (!preferTunnel || !isLocalOnlyUrl(room.watchUrl)) {
        state.tunnelError = null;
        state.preparingLink = false;
        state.status = liveStatus;
        updateOverlayStats();
        await deliverIfRequested(room.watchUrl, null);
        return;
    }

    // Cold-start path: stream is already live locally while the warm Quick Tunnel finishes DNS verification.
    const native = getNative();
    if (typeof native?.getRoomStatus !== "function") {
        const msg = "No se pudo consultar el estado del túnel público.";
        state.tunnelError = msg;
        state.preparingLink = false;
        updateOverlayStats();
        await deliverIfRequested(room.watchUrl, msg);
        return;
    }

    if (state.tunnelWaitTimer != null) {
        window.clearInterval(state.tunnelWaitTimer);
        state.tunnelWaitTimer = null;
    }
    state.tunnelError = null;
    state.preparingLink = true;
    state.status = `${liveStatus} • Preparando enlace…`;
    updateOverlayStats();
    logDiag("tunnel not warm yet; streaming locally while waiting for verified public URL");

    const startedWait = Date.now();
    const maxWaitMs = 45_000;
    const poll = async () => {
        if (startSeq !== mySeq || activeShare !== state) {
            if (state.tunnelWaitTimer != null) {
                window.clearInterval(state.tunnelWaitTimer);
                state.tunnelWaitTimer = null;
            }
            return;
        }
        try {
            const res = await native.getRoomStatus();
            const updatedRoom = res?.room;
            const tun = res?.tunnel;
            if (updatedRoom?.watchUrl && !isLocalOnlyUrl(updatedRoom.watchUrl)) {
                if (state.tunnelWaitTimer != null) {
                    window.clearInterval(state.tunnelWaitTimer);
                    state.tunnelWaitTimer = null;
                }
                state.room = updatedRoom;
                state.tunnelError = null;
                state.preparingLink = false;
                state.status = liveStatus;
                updateOverlayStats();
                syncCallTileShareWidgets();
                logDiag(`deferred public tunnel ready in ${Date.now() - startedWait}ms: ${String(updatedRoom.watchUrl).split("?")[0]}`);
                await deliverIfRequested(updatedRoom.watchUrl, null);
                return;
            }
            if (tun && !tun.starting && !tun.running && tun.error) {
                if (state.tunnelWaitTimer != null) {
                    window.clearInterval(state.tunnelWaitTimer);
                    state.tunnelWaitTimer = null;
                }
                state.tunnelError = tun.error;
                state.preparingLink = false;
                state.status = `${liveStatus} • Solo LAN (túnel no disponible)`;
                updateOverlayStats();
                logDiag(`deferred public tunnel failed early: ${tun.error}`);
                await deliverIfRequested(state.room?.watchUrl || room.watchUrl, tun.error);
                return;
            }
        } catch {}

        if (Date.now() - startedWait >= maxWaitMs) {
            if (state.tunnelWaitTimer != null) {
                window.clearInterval(state.tunnelWaitTimer);
                state.tunnelWaitTimer = null;
            }
            const msg = "El túnel público tardó demasiado. Clic en enviar para reintentar.";
            state.tunnelError = msg;
            state.preparingLink = false;
            state.status = `${liveStatus} • Solo LAN`;
            updateOverlayStats();
            logDiag("deferred public tunnel timed out after 45s");
            await deliverIfRequested(state.room?.watchUrl || room.watchUrl, msg);
        }
    };

    void poll();
    state.tunnelWaitTimer = window.setInterval(() => {
        void poll();
    }, 800);
}

async function startShareFlow(
    source: NativeCaptureSource | null,
    deviceId?: string,
    deviceLabel?: string,
    skipNativeGpu = false
): Promise<void> {
    const native = getNative();
    if (!native) {
        showToast("ScreenShare Enhanced: falta el puente nativo (chain-loader).");
        return;
    }

    await stopActiveShare({ rotateTunnel: false });
    const mySeq = ++startSeq;

    // Clamp target FPS cleanly to selected monitor's real refresh rate (prevents 120fps failure on 60Hz!)
    if (source?.refreshHz && source.refreshHz > 1) {
        detectedMaxRefreshHz = Math.max(60, source.refreshHz);
    }
    if (currentConfig.fps > detectedMaxRefreshHz) {
        currentConfig.fps = detectedMaxRefreshHz >= 80 ? 80 : 60;
    }

    const profile = configToProfile(currentConfig);
    const currentUser = UserStore.getCurrentUser();
    const hostName = currentUser?.globalName || currentUser?.username || "Host";
    const activeVc = getActiveVoiceChannel();
    const channelId = activeVc?.id || getCurrentChannel()?.id || null;
    const channelName = activeVc?.name || "Llamada";
    const channelPath = activeVc?.path || window.location.pathname;
    const shareTitle = source?.title || deviceLabel || "Pantalla";

    // Mount the floating PiP IMMEDIATELY with a clean circular gold loading spinner!
    const pendingState: ActiveShareState = {
        starting: true,
        startedAtMs: Date.now(),
        voiceChannelId: channelId,
        guildId: activeVc?.guildId || null,
        isDmCall: Boolean(activeVc?.isDm),
        stream: null,
        nativeGpuMode: false,
        nativeStatsTimer: null,
        previewThumbUrl: source?.thumbnailDataUrl,
        source,
        deviceId,
        room: null,
        sourceTitle: shareTitle,
        channelName,
        channelPath,
        hostName,
        audioMode: "Iniciando…",
        status: "Iniciando…",
        stats: null,
        hostSession: null,
        wasapiHandle: null,
        audioTrack: null,
        watchdogTimer: null,
        recovering: false
    };
    activeShare = pendingState;
    mountOverlay();
    syncVoiceCallButtonLiveState();

    const customWatchBase = String(settings.store.customWatchBaseUrl || "").trim();
    const preferTunnel = Boolean(settings.store.autoTunnel) && !customWatchBase && !String(settings.store.customSignalingUrl || "").trim();
    const uploadBudgetMbps = Number(settings.store.uploadBudgetMbps || 0) || 0;
    const maxDirectViewers = Number(settings.store.maxDirectViewers || 3) || 3;
    const maxRelayViewers = Number(settings.store.maxRelayViewers ?? 2);
    const turnUrl = String(settings.store.customTurnUrl || "").trim();
    const turnUsername = String(settings.store.customTurnUser || "").trim();
    const turnCredential = String(settings.store.customTurnPass || "").trim();
    const turnRestSecret = String(settings.store.turnRestSecret || "").trim();
    const forceTurnRelay = Boolean(settings.store.forceTurnRelay) && Boolean(turnUrl);
    const nativeHandle = source
        ? (source.hwnd || Number(String(source.id || "").match(/^(?:screen|window):(\d+)/)?.[1] || 0))
        : 0;
    const canTryNative = Boolean(!skipNativeGpu && !deviceId && source && nativeHandle > 0 && typeof native.startNativeStream === "function");

    // Run room+tunnel creation, native GPU engine startup, and thumbnail blur IN PARALLEL to slash startup latency!
    let roomResult: { room: RoomInfo; daemon: any };
    let gpuRes: any = null;
    let blurredThumb: string | null = null;
    try {
        const [roomData, nativeAttempt, blurred] = await Promise.all([
            native.createRoom({
                hostName,
                profile: profile.label,
                sourceTitle: shareTitle,
                preferTunnel,
                streamBitrateBps: profile.maxBitrateBps,
                maxWidth: profile.width,
                maxHeight: profile.height,
                maxFps: profile.fps,
                uploadBudgetMbps,
                maxDirectViewers,
                maxRelayViewers,
                customWatchBaseUrl: customWatchBase || undefined,
                turnUrl: turnUrl || undefined,
                turnUsername: turnUsername || undefined,
                turnCredential: turnCredential || undefined,
                turnRestSecret: turnRestSecret || undefined,
                forceTurnRelay
            }),
            canTryNative
                ? native.startNativeStream({
                    kind: source!.kind,
                    hwnd: nativeHandle,
                    width: profile.width,
                    height: profile.height,
                    fps: profile.fps,
                    bitrateBps: profile.maxBitrateBps
                }).catch((err: any) => {
                    logDiag(`startNativeStream failed: ${err?.message || err}`);
                    console.warn("[ScreenShareEnhanced] Motor GPU nativo no disponible, usando fallback Electron:", err);
                    return null;
                })
                : Promise.resolve(null),
            source?.thumbnailDataUrl
                ? blurImageDataUrl(source.thumbnailDataUrl).catch(() => null)
                : Promise.resolve(null)
        ]);
        roomResult = roomData;
        gpuRes = nativeAttempt;
        blurredThumb = blurred;
    } catch (err: any) {
        logDiag(`startEnhancedShare error: ${err?.message || err}`);
        if (startSeq === mySeq && activeShare === pendingState) {
            await stopActiveShare();
        }
        showToast(`Error al iniciar: ${err?.message || "desconocido"}`);
        return;
    }

    // If user clicked Stop or started a new share while initializing, abort cleanly without posting any link!
    if (startSeq !== mySeq || activeShare !== pendingState) {
        return;
    }

    const { room, daemon } = roomResult;
    const startedNativeGpu = Boolean(gpuRes?.ok);
    logDiag(
        `stream started: nativeGpu=${startedNativeGpu} kind=${source?.kind || "device"} title="${shareTitle}" ` +
        `proc="${source?.processName || ""}" pid=${source?.pid || 0} refreshHz=${source?.refreshHz || 0} ` +
        `res=${profile.width}x${profile.height}@${profile.fps} br=${profile.maxBitrateBps} ` +
        `enc=${gpuRes?.stats?.encoder || "none"} hw=${gpuRes?.stats?.hardware ?? "?"} adapter="${gpuRes?.stats?.adapter || "?"}" ` +
        `watchUrl=${String(room?.watchUrl || "").split("?")[0]}`
    );

    if (startedNativeGpu) {
        if (blurredThumb) {
            try { await native.uploadRoomPreview(blurredThumb); } catch {}
        }
        if (startSeq !== mySeq || activeShare !== pendingState) return;

        pendingState.starting = false;
        pendingState.startedAtMs = Date.now();
        pendingState.nativeGpuMode = true;
        pendingState.daemonInfo = { controlPort: daemon.controlPort, token: daemon.token };
        pendingState.room = room;
        pendingState.audioMode = "GPU Zero-Copy";
        pendingState.status = "En vivo • NVENC GPU";
        pendingState.stats = {
            codec: "H264",
            encoder: gpuRes?.stats?.hardware === false ? (gpuRes?.stats?.encoder || "SW") : `NVENC GPU (${gpuRes?.stats?.encoder || "HW"})`,
            width: profile.width,
            height: profile.height,
            fps: profile.fps,
            mbps: 0,
            rttMs: 0,
            packetsLost: 0,
            viewers: 0,
            viewerNames: [],
            linkType: "P2P Directo",
            audioMode: "GPU Zero-Copy"
        };

        let statsTick = 0;
        let triggeredZeroFrameFallback = false;
        pendingState.nativeStatsTimer = window.setInterval(async () => {
            if (activeShare !== pendingState) return;
            try {
                const st = await native.getNativeStreamStats();
                if (st && activeShare === pendingState) {
                    statsTick++;
                    if (statsTick % 5 === 1) {
                        logDiag(
                            `host-stats enc="${st.encoder || "?"}" hw=${st.hardware} adapter="${st.adapter || "?"}" ` +
                            `res=${st.width || profile.width}x${st.height || profile.height} fps=${st.encodedFps ?? 0} ` +
                            `mbps=${st.mbps ?? 0} effBr=${Math.round((st.effectiveBitrateBps || 0) / 1000)}k ` +
                            `loss=${st.worstLossPct ?? 0}% rtt=${st.maxRttMs != null ? Math.round(st.maxRttMs) : "-"}ms ` +
                            `pkts=${st.packetsSent ?? 0} kf=${st.keyframes ?? 0} viewers=${st.viewers ?? 0} ` +
                            `(d:${st.directViewers ?? 0} s:${st.swarmViewers ?? 0} r:${st.relayViewers ?? 0}) err=${st.lastError || "none"}`
                        );
                    }
                    if (
                        !triggeredZeroFrameFallback &&
                        typeof st.lastError === "string" &&
                        st.lastError.startsWith("WGC_ZERO_FRAMES") &&
                        Number(st.packetsSent || 0) === 0
                    ) {
                        triggeredZeroFrameFallback = true;
                        logDiag("Auto-fallback: WGC produced 0 frames in 4s; stopping native stream and falling back to Electron WebRTC");
                        showToast("La captura GPU no recibió frames (juego/fullscreen protegido); cambiando a modo compatible automáticamente…");
                        const fallbackSource = source;
                        const fallbackDeviceId = deviceId;
                        const fallbackDeviceLabel = deviceLabel;
                        await stopActiveShare({ rotateTunnel: false });
                        void startShareFlow(fallbackSource, fallbackDeviceId, fallbackDeviceLabel, true);
                        return;
                    }
                    pendingState.stats = {
                        codec: "H264",
                        encoder: st.hardware ? `NVENC GPU (${st.encoder || "HW"})` : (st.encoder || "SW"),
                        width: st.width || profile.width,
                        height: st.height || profile.height,
                        fps: Math.round(st.encodedFps || 0),
                        mbps: Number(Number(st.mbps || 0).toFixed(2)),
                        rttMs: st.maxRttMs != null ? Math.round(st.maxRttMs) : 0,
                        packetsLost: Math.round(st.worstLossPct || 0),
                        viewers: Number(st.viewers || 0),
                        viewerNames: Array.isArray(st.viewerNames) ? st.viewerNames : [],
                        linkType: forceTurnRelay ? "Relay TURN" : "P2P Directo",
                        audioMode: "Opus 128k",
                        qualityCapReason: typeof st.qualityCapReason === "string" ? st.qualityCapReason : null,
                        routing: st.routing && typeof st.routing === "object" ? st.routing : null
                    };
                    updateOverlayStats();
                }
            } catch {}
        }, 1000);

        mountOverlay();
        overlayRoot?.classList.remove("loading");
        updateOverlayStats();
        syncVoiceCallButtonLiveState();
        syncCallTileShareWidgets();

        // Stream & preview are already live locally (<1s): publish immediately if warm tunnel
        // is ready, or wait in the background without blocking the host if still warming up.
        const linkLabel = source?.kind === "screen"
            ? `Ver pantalla de ${hostName}`
            : `Ver ${shareTitle}`;
        void publishInviteOrWaitForTunnel(
            pendingState,
            mySeq,
            channelId,
            linkLabel,
            preferTunnel,
            "En vivo • NVENC GPU"
        );
        return;
    }

    // Fallback path (non-Windows or virtual capture device): Electron WebRTC
    const stream = await acquireCaptureStream(source, profile, deviceId);
    if (startSeq !== mySeq || activeShare !== pendingState) {
        for (const t of stream.getTracks()) { try { t.stop(); } catch {} }
        return;
    }

    // Capture a fresh preview frame and destructively blur it so text is completely unreadable
    const rawSnapshot = (await captureStreamSnapshotDataUrl(stream)) || source?.thumbnailDataUrl || null;
    const snapshot = rawSnapshot ? await blurImageDataUrl(rawSnapshot) : null;
    if (snapshot) {
        try { await native.uploadRoomPreview(snapshot); } catch {}
    }

    let wasapiHandle: WasapiTrackHandle | null = null;
    let audioTrack: MediaStreamTrack | null = null;
    let audioMode = "Sin audio";
    if (!deviceId && source) {
        try {
            let target: AudioTarget;
            if (source.kind === "window" && source.pid > 0) {
                target = { mode: "includeProcessTree", pid: source.pid };
            } else if (settings.store.excludeDiscordAudio && daemon.discordPid > 0) {
                target = { mode: "excludeProcessTree", pid: daemon.discordPid };
            } else {
                target = { mode: "systemLoopback" };
            }
            const status = await native.startAudioLoopback(target);
            wasapiHandle = await createWasapiAudioTrack(daemon.controlPort, daemon.token);
            audioTrack = wasapiHandle.track;
            audioTrack.enabled = !currentConfig.muted;
            stream.addTrack(audioTrack);
            audioMode = status.mode === "include-process"
                ? `App aislada (PID ${source.pid})`
                : status.mode === "exclude-process"
                    ? "Sin eco de Discord"
                    : "Sistema";
        } catch {
            audioMode = "Audio fallback";
        }
    } else {
        audioMode = "Dispositivo";
    }

    if (startSeq !== mySeq || activeShare !== pendingState) {
        try { wasapiHandle?.close(); } catch {}
        for (const t of stream.getTracks()) { try { t.stop(); } catch {} }
        return;
    }

    const customWs = String(settings.store.customSignalingUrl || "").trim();
    // Host runs on the same PC as screenshare-daemon: connect locally (0 ms, immune to tunnel hairpin/drops)
    const wsUrl = customWs || room.localWsUrl || room.lanWsUrl || room.publicWsUrl || "";

    const hostSession = new ScreenShareHostSession({
        stream,
        profile,
        wsUrl,
        roomId: room.roomId,
        hostToken: room.hostToken,
        iceServers: buildIceServers(),
        iceTransportPolicy: forceTurnRelay ? "relay" : "all",
        audioModeLabel: audioMode,
        onStatus: s => {
            if (activeShare === pendingState) pendingState.status = s;
        },
        onStats: stats => {
            if (activeShare === pendingState) {
                pendingState.stats = stats;
                updateOverlayStats();
            }
        },
        onClosed: () => {
            void stopActiveShare();
        }
    });

    pendingState.starting = false;
    pendingState.startedAtMs = Date.now();
    pendingState.stream = stream;
    pendingState.nativeGpuMode = false;
    pendingState.room = room;
    pendingState.audioMode = audioMode;
    pendingState.status = "En vivo";
    pendingState.hostSession = hostSession;
    pendingState.wasapiHandle = wasapiHandle;
    pendingState.audioTrack = audioTrack;

    hostSession.start();
    mountOverlay();
    startCaptureWatchdog(pendingState);
    syncVoiceCallButtonLiveState();
    syncCallTileShareWidgets();

    const fallbackLinkLabel = source?.kind === "screen"
        ? `Ver pantalla de ${hostName}`
        : `Ver ${shareTitle}`;
    void publishInviteOrWaitForTunnel(
        pendingState,
        mySeq,
        channelId,
        fallbackLinkLabel,
        preferTunnel,
        "En vivo"
    );
}

/* === 100% Pure-DOM Discord-Clone Picker Modal === */
function closeEnhancedPickerModal() {
    closeActiveMenu();
    if (pickerKeyHandler) {
        window.removeEventListener("keydown", pickerKeyHandler, true);
        pickerKeyHandler = null;
    }
    if (pickerModalRoot) {
        pickerModalRoot.remove();
        pickerModalRoot = null;
    }
}

function openEnhancedPickerModal() {
    closeEnhancedPickerModal();

    let tab: PickerTab = "apps";
    let sources: NativeCaptureSource[] = [];
    let devices: Array<{ deviceId: string; label: string }> = [];
    let loading = true;
    let starting = false;
    let errorMsg: string | null = null;
    let loopbackOk = true;

    const backdrop = document.createElement("div");
    backdrop.className = "sse-backdrop";
    backdrop.id = "sse-picker-backdrop";
    backdrop.addEventListener("click", ev => {
        if (ev.target === backdrop) closeEnhancedPickerModal();
    });

    const modal = document.createElement("div");
    modal.className = "sse-clone-modal";
    modal.addEventListener("click", ev => ev.stopPropagation());
    modal.addEventListener("mousedown", ev => ev.stopPropagation());

    const top = document.createElement("div");
    top.className = "sse-clone-top";
    const tabsWrap = document.createElement("div");
    tabsWrap.className = "sse-tabs";

    const makeTabBtn = (id: PickerTab, iconSvg: string, label: string) => {
        const b = document.createElement("button");
        b.type = "button";
        b.className = "sse-tab";
        b.innerHTML = `${iconSvg}<span>${label}</span>`;
        b.onclick = () => {
            tab = id;
            closeActiveMenu();
            render();
        };
        return b;
    };

    const tabApps = makeTabBtn("apps", APPS_ICON_SVG, "Aplicaciones");
    const tabScreens = makeTabBtn("screens", MONITOR_ICON_SVG, "Pantalla completa");
    const tabDevices = makeTabBtn("devices", CAMERA_ICON_SVG, "Dispositivos");
    tabsWrap.append(tabApps, tabScreens, tabDevices);
    top.appendChild(tabsWrap);

    const errorEl = document.createElement("div");
    errorEl.className = "sse-error-banner";
    errorEl.style.display = "none";

    const fwBanner = document.createElement("div");
    fwBanner.className = "sse-error-banner";
    fwBanner.style.cssText = "display:none;align-items:center;justify-content:space-between;gap:12px;background:rgba(245,197,66,0.12);border:1px solid rgba(245,197,66,0.38);color:#ffe08a;";
    const fwText = document.createElement("span");
    fwText.textContent = "El Firewall de Windows puede bloquear el P2P directo.";
    const fwBtn = document.createElement("button");
    fwBtn.type = "button";
    fwBtn.textContent = "Permitir P2P";
    fwBtn.style.cssText = "background:linear-gradient(135deg,#c98a12,#f5c542);color:#09090d;border:none;border-radius:8px;padding:6px 12px;font-weight:700;font-size:12px;cursor:pointer;white-space:nowrap;";
    fwBtn.onclick = () => {
        fwBtn.disabled = true;
        fwBtn.textContent = "Esperando UAC…";
        void requestFirewallAllow(() => {
            fwBtn.disabled = false;
            fwBtn.textContent = "Permitir P2P";
            fwBanner.style.display = (firewallStatus.supported && !firewallStatus.allowed) ? "flex" : "none";
        });
    };
    fwBanner.append(fwText, fwBtn);

    const scroll = document.createElement("div");
    scroll.className = "sse-clone-scroll";

    const footer = document.createElement("div");
    footer.className = "sse-clone-footer";

    const qualityBtn = document.createElement("button");
    qualityBtn.type = "button";
    qualityBtn.className = "sse-quality-summary";
    qualityBtn.title = "Cambiar calidad y modo";

    const footerActions = document.createElement("div");
    footerActions.className = "sse-footer-actions";

    const stopBtn = document.createElement("button");
    stopBtn.type = "button";
    stopBtn.className = "sse-stop-btn";
    stopBtn.textContent = "Detener";
    stopBtn.style.display = activeShare ? "inline-flex" : "none";
    stopBtn.onclick = () => {
        void stopActiveShare();
        closeEnhancedPickerModal();
    };

    const gearBtn = document.createElement("button");
    gearBtn.type = "button";
    gearBtn.className = "sse-gear-btn";
    gearBtn.title = "Opciones de transmisión";
    gearBtn.innerHTML = GEAR_ICON_SVG;

    const openMenu = () => openSettingsMenu(gearBtn, renderFooter, { loopbackOk });
    gearBtn.onclick = openMenu;
    qualityBtn.onclick = openMenu;

    footerActions.append(stopBtn, gearBtn);
    footer.append(qualityBtn, footerActions);
    modal.append(top, errorEl, fwBanner, scroll, footer);
    backdrop.appendChild(modal);

    const launch = (
        source: NativeCaptureSource | null,
        device?: { deviceId: string; label: string }
    ) => {
        if (starting) return;
        starting = true;
        // Close picker immediately and let the floating PiP show the loading spinner right away!
        closeEnhancedPickerModal();
        if (device) {
            void startShareFlow(null, device.deviceId, device.label);
        } else {
            void startShareFlow(source);
        }
    };

    const renderFooter = () => {
        const p = configToProfile(currentConfig);
        const resLabel = p.height === 2160 ? "Fuente" : `${p.height}p`;
        const brPreset = BITRATE_PRESETS.find(b => b.id === currentConfig.bitrateId);
        const brText = brPreset && brPreset.bps > 0
            ? brPreset.valueText
            : `Auto (${Math.round(p.maxBitrateBps / 1_000_000)} Mbps)`;
        qualityBtn.innerHTML = `<strong>${starting ? "Iniciando…" : p.label}<span class="sse-gold-dot"></span></strong><span>${resLabel} &nbsp;•&nbsp; ${p.fps}fps &nbsp;•&nbsp; ${brText}</span>`;
    };

    const makeCard = (
        titleText: string,
        thumbUrl: string | undefined,
        placeholderSvg: string,
        iconUrl: string | undefined,
        onClickStart: () => void
    ) => {
        const card = document.createElement("button");
        card.type = "button";
        card.className = "sse-card";
        card.onclick = onClickStart;

        const preview = document.createElement("div");
        preview.className = "sse-card-preview";
        if (thumbUrl) {
            const img = document.createElement("img");
            img.src = thumbUrl;
            img.alt = titleText;
            img.onerror = () => {
                preview.innerHTML = `<div class="sse-card-placeholder">${placeholderSvg}</div>`;
            };
            preview.appendChild(img);
        } else {
            preview.innerHTML = `<div class="sse-card-placeholder">${placeholderSvg}</div>`;
        }

        const cta = document.createElement("div");
        cta.className = "sse-card-hover-cta";
        cta.innerHTML = `<span>${SHARE_MONITOR_CUTOUT_SVG} Compartir pantalla</span>`;
        preview.appendChild(cta);

        const caption = document.createElement("div");
        caption.className = "sse-card-caption";
        if (iconUrl) {
            const icon = document.createElement("img");
            icon.className = "sse-card-icon";
            icon.src = iconUrl;
            icon.alt = "";
            icon.onerror = () => {
                const fb = document.createElement("span");
                fb.className = "sse-card-icon-fallback";
                fb.innerHTML = placeholderSvg;
                icon.replaceWith(fb);
            };
            caption.appendChild(icon);
        } else {
            const fb = document.createElement("span");
            fb.className = "sse-card-icon-fallback";
            fb.innerHTML = placeholderSvg;
            caption.appendChild(fb);
        }

        const title = document.createElement("span");
        title.className = "sse-card-title";
        title.textContent = titleText;
        caption.appendChild(title);

        card.append(preview, caption);
        return card;
    };

    const render = () => {
        tabApps.classList.toggle("active", tab === "apps");
        tabScreens.classList.toggle("active", tab === "screens");
        tabDevices.classList.toggle("active", tab === "devices");

        errorEl.style.display = errorMsg ? "block" : "none";
        errorEl.textContent = errorMsg || "";

        scroll.innerHTML = "";
        if (loading) {
            const empty = document.createElement("div");
            empty.className = "sse-empty-state";
            empty.textContent = "Cargando fuentes disponibles…";
            scroll.appendChild(empty);
            renderFooter();
            return;
        }

        const grid = document.createElement("div");
        grid.className = "sse-clone-grid";

        if (tab === "apps") {
            const apps = sources.filter(s => s.kind === "window");
            if (apps.length === 0) {
                const empty = document.createElement("div");
                empty.className = "sse-empty-state";
                empty.textContent = "No se encontraron ventanas visibles.";
                scroll.appendChild(empty);
            } else {
                for (const s of apps) {
                    grid.appendChild(makeCard(s.title, s.thumbnailDataUrl, APPS_ICON_SVG, s.appIconDataUrl, () => { void launch(s); }));
                }
                scroll.appendChild(grid);
            }
        } else if (tab === "screens") {
            const screens = sources.filter(s => s.kind === "screen");
            if (screens.length === 0) {
                const empty = document.createElement("div");
                empty.className = "sse-empty-state";
                empty.textContent = "No se encontraron pantallas.";
                scroll.appendChild(empty);
            } else {
                for (const s of screens) {
                    grid.appendChild(makeCard(s.title, s.thumbnailDataUrl, MONITOR_ICON_SVG, undefined, () => { void launch(s); }));
                }
                scroll.appendChild(grid);
            }
        } else {
            if (devices.length === 0) {
                const empty = document.createElement("div");
                empty.className = "sse-empty-state";
                empty.textContent = "No hay cámaras ni capturadoras conectadas.";
                scroll.appendChild(empty);
            } else {
                for (const d of devices) {
                    grid.appendChild(makeCard(d.label, undefined, CAMERA_ICON_SVG, undefined, () => { void launch(null, d); }));
                }
                scroll.appendChild(grid);
            }
        }

        renderFooter();
    };

    pickerKeyHandler = ev => {
        if (ev.key === "Escape") {
            if (activeMenuCleanup) closeActiveMenu();
            else closeEnhancedPickerModal();
        }
    };
    window.addEventListener("keydown", pickerKeyHandler, true);
    document.body.appendChild(backdrop);
    pickerModalRoot = backdrop;
    render();

    const native = getNative();
    if (!native) {
        loading = false;
        errorMsg = "Puente nativo no disponible. Comprueba que chain-loader esté cargado.";
        render();
        return;
    }

    const applySourcesResponse = (resp: any) => {
        if (pickerModalRoot !== backdrop || !resp) return;
        sources = resp.sources || [];
        loopbackOk = Boolean(resp.processLoopbackSupported);
        const maxHz = sources
            .filter(s => s.kind === "screen" && s.refreshHz && s.refreshHz > 1)
            .reduce((m, s) => Math.max(m, s.refreshHz || 0), 0);
        if (maxHz > 0) {
            detectedMaxRefreshHz = maxHz;
            if (currentConfig.fps > maxHz) {
                currentConfig.fps = maxHz >= 80 ? 80 : 60;
            }
        }
    };

    // Load cached sources instantaneously (stale-while-revalidate), then refresh fresh thumbnails in background!
    Promise.all([
        native.listCaptureSources(),
        navigator.mediaDevices.enumerateDevices().catch(() => []),
        typeof native.checkFirewallStatus === "function"
            ? native.checkFirewallStatus().catch(() => ({ supported: false, allowed: true }))
            : Promise.resolve({ supported: false, allowed: true })
    ])
        .then(([resp, mediaDevs, fw]: [any, MediaDeviceInfo[], any]) => {
            if (pickerModalRoot !== backdrop) return;
            applySourcesResponse(resp);
            if (fw && typeof fw.supported === "boolean") {
                firewallStatus = { supported: fw.supported, allowed: Boolean(fw.allowed) };
                fwBanner.style.display = (firewallStatus.supported && !firewallStatus.allowed) ? "flex" : "none";
            }

            devices = (mediaDevs || [])
                .filter(d => d.kind === "videoinput")
                .map((d, i) => ({
                    deviceId: d.deviceId,
                    label: d.label || `Dispositivo de vídeo ${i + 1}`
                }));

            // Silent background refresh only when the first response came from cache
            if (resp?.cached && typeof native.listCaptureSources === "function") {
                void native.listCaptureSources({ forceRefresh: true })
                    .then(fresh => {
                        if (pickerModalRoot !== backdrop || !fresh) return;
                        applySourcesResponse(fresh);
                        render();
                    })
                    .catch(() => {});
            }
        })
        .catch((e: any) => {
            if (pickerModalRoot === backdrop) {
                errorMsg = e?.message || "No se pudieron listar pantallas/ventanas.";
            }
        })
        .finally(() => {
            if (pickerModalRoot === backdrop) {
                loading = false;
                render();
            }
        });
}

/* === Voice Call Control Bar Injection === */
function findHorizontalControlRow(anchorBtn: HTMLElement, stopAt: HTMLElement): HTMLElement | null {
    let node: HTMLElement | null = anchorBtn.parentElement;
    while (node && node !== stopAt) {
        const style = window.getComputedStyle(node);
        const isFlexRow = style.display.includes("flex") && !style.flexDirection.startsWith("column");
        const directButtons = Array.from(node.children).filter(el => el.querySelector("button") || el.tagName === "BUTTON");
        if (isFlexRow && directButtons.length >= 2) return node;
        node = node.parentElement;
    }
    return anchorBtn.parentElement;
}

function injectVoiceCallBarButton() {
    const callContainers = Array.from(document.querySelectorAll<HTMLElement>('[class*="callContainer_"]'));
    for (const callEl of callContainers) {
        if (callEl.querySelector("[data-sse-call-btn]")) continue;

        const buttons = Array.from(callEl.querySelectorAll("button"));
        const shareBtn = buttons.find(b =>
            /compartir.*pantalla|share.*screen|go live|dejar de transmitir|stop streaming/i.test(
                b.getAttribute("aria-label") || ""
            )
        );
        const disconnectBtn = buttons.find(b =>
            /disconnect|desconectar|salir|leave/i.test(b.getAttribute("aria-label") || "") ||
            /disconnect|redButton/i.test(b.className || "")
        );
        const anchorBtn = shareBtn || disconnectBtn;
        if (!anchorBtn) continue;

        const hostRow = findHorizontalControlRow(anchorBtn, callEl);
        if (!hostRow || hostRow.querySelector("[data-sse-call-btn]")) continue;

        const wrap = document.createElement("div");
        wrap.className = "sse-voice-bar-wrap";
        wrap.dataset.sseCallWrap = "1";

        const btn = document.createElement("button");
        btn.type = "button";
        btn.dataset.sseCallBtn = "1";
        btn.className = `sse-voice-bar-btn${activeShare ? " live" : ""}`;
        btn.setAttribute("aria-label", "Enhanced");
        btn.innerHTML = `${SHARE_MONITOR_CUTOUT_SVG}<span class="sse-live-dot" style="display:${activeShare ? "block" : "none"}"></span>`;
        btn.onmouseenter = () => {
            const n = getNative();
            if (n && typeof n.listCaptureSources === "function") {
                void n.listCaptureSources().catch(() => {});
            }
        };
        btn.onclick = e => {
            e.preventDefault();
            e.stopPropagation();
            openEnhancedPickerModal();
        };

        const tooltip = document.createElement("div");
        tooltip.className = "sse-enhanced-tooltip";
        tooltip.innerHTML =
            `<span class="sse-enhanced-text">Enhanced</span>` +
            `<span class="sse-sparkle s1">✦</span>` +
            `<span class="sse-sparkle s2">✦</span>` +
            `<span class="sse-sparkle s3">✦</span>` +
            `<span class="sse-sparkle s4">✦</span>` +
            `<span class="sse-sparkle s5">✦</span>` +
            `<span class="sse-sparkle s6">✦</span>` +
            `<span class="sse-sparkle s7">✦</span>`;

        wrap.append(btn, tooltip);

        let directAnchor: HTMLElement | null = anchorBtn;
        while (directAnchor && directAnchor.parentElement !== hostRow) {
            directAnchor = directAnchor.parentElement;
        }
        if (shareBtn && directAnchor?.parentElement === hostRow) {
            hostRow.insertBefore(wrap, directAnchor.nextSibling);
        } else if (directAnchor?.parentElement === hostRow) {
            hostRow.insertBefore(wrap, directAnchor);
        } else {
            hostRow.appendChild(wrap);
        }
    }
}

function removeInjectedButtons() {
    for (const el of Array.from(document.querySelectorAll("[data-sse-call-wrap]"))) {
        el.remove();
    }
}

function scheduleDomSync() {
    if (domSyncTimer !== null) return;
    domSyncTimer = window.setTimeout(() => {
        domSyncTimer = null;
        injectVoiceCallBarButton();
        syncCallTileShareWidgets();
        syncChatInviteCards();
    }, 220);
}

/* === Golden Chat Embed Card & Clickable Preview Image === */
function buildPreviewUrlFromWatch(watchUrl: string): string | null {
    try {
        const u = new URL(watchUrl);
        if (!u.pathname.includes("/watch")) return null;
        const room = u.searchParams.get("room");
        const token = u.searchParams.get("token");
        if (!room || !token) return null;
        return `${u.origin}/preview.jpg?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}`;
    } catch {
        return null;
    }
}

let inCallViewerRoot: HTMLElement | null = null;
let inCallViewerUrl: string | null = null;
let inCallViewerTile: HTMLElement | null = null;
let inCallViewerExpanded = false;
let activeIrohWatchSessionId: string | null = null;
let irohOpenSeq = 0;
const ownedClipSessions = new Set<string>();
let inCallViewerKeyHandler: ((ev: KeyboardEvent) => void) | null = null;
let viewerDiagMsgHandler: ((ev: MessageEvent) => void) | null = null;
let liveCheckTimer: number | null = null;

interface LiveCacheEntry {
    alive: boolean;
    checkedAt: number;
    pending: boolean;
}
const roomLiveCache = new Map<string, LiveCacheEntry>();

function logDiag(msg: string): void {
    try {
        const native = getNative();
        if (typeof native?.appendDiagnosticLog === "function") {
            void native.appendDiagnosticLog(msg).catch(() => {});
        }
    } catch {}
}

function isBadTunnelHost(url: string): boolean {
    try {
        const host = new URL(url).hostname.toLowerCase();
        return host === "api.trycloudflare.com" || host === "www.trycloudflare.com" || host === "try.trycloudflare.com";
    } catch {
        return false;
    }
}

function checkRoomAlive(watchUrl: string): boolean {
    if (isBadTunnelHost(watchUrl)) return false;
    const now = Date.now();
    const entry = roomLiveCache.get(watchUrl);
    // Short negative TTL (3s) so newly started streams appear fast on Windows & macOS
    const ttl = entry?.alive ? 6_000 : 3_000;
    if (entry && (entry.pending || now - entry.checkedAt < ttl)) {
        return entry.alive;
    }

    const next: LiveCacheEntry = { alive: entry?.alive ?? false, checkedAt: now, pending: true };
    roomLiveCache.set(watchUrl, next);
    if (roomLiveCache.size > 100) {
        const pruneCutoff = now - 60_000;
        for (const [k, v] of roomLiveCache) {
            if (roomLiveCache.size <= 64) break;
            if (!v.pending && (!v.alive || v.checkedAt < pruneCutoff) && k !== inCallViewerUrl) {
                roomLiveCache.delete(k);
            }
        }
    }

    void (async () => {
        let alive = false;
        let status = 0;
        const native = getNative();
        if (typeof native?.checkRoomAlive === "function") {
            try {
                const res = await native.checkRoomAlive(watchUrl);
                alive = Boolean(res?.alive);
                status = Number(res?.status || 0);
            } catch {}
        } else {
            try {
                const u = new URL(watchUrl);
                const room = u.searchParams.get("room") || "";
                const token = u.searchParams.get("token") || "";
                if (room && token) {
                    const ctrl = new AbortController();
                    const t = window.setTimeout(() => ctrl.abort(), 4_500);
                    try {
                        const res = await fetch(
                            `${u.origin}/api/room-alive?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}`,
                            { method: "GET", cache: "no-store", signal: ctrl.signal }
                        );
                        status = res.status;
                        if (res.ok) {
                            const json = await res.json().catch(() => null);
                            alive = json?.alive === true;
                        } else if (res.status === 404) {
                            const text = await res.text().catch(() => "");
                            if (!text.includes('"alive"')) {
                                const prev = await fetch(
                                    `${u.origin}/preview.jpg?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}`,
                                    { method: "GET", cache: "no-store", signal: ctrl.signal }
                                );
                                status = prev.status;
                                alive = prev.ok;
                            }
                        }
                    } finally {
                        window.clearTimeout(t);
                    }
                }
            } catch {
                alive = false;
            }
        }
        const prevAlive = roomLiveCache.get(watchUrl)?.alive;
        roomLiveCache.set(watchUrl, { alive, checkedAt: Date.now(), pending: false });
        if (prevAlive !== alive) {
            logDiag(`room-alive changed: alive=${alive} status=${status} url=${watchUrl.split("?")[0]}`);
            if (!alive && inCallViewerUrl === watchUrl) {
                closeInCallViewer();
            }
            scheduleDomSync();
        }
    })();

    return next.alive;
}

function toggleInCallViewerExpand() {
    if (!inCallViewerRoot) return;
    const callEl = Array.from(document.querySelectorAll<HTMLElement>('[class*="callContainer_"]'))
        .find(el => {
            const r = el.getBoundingClientRect();
            return r.width >= 200 && r.height >= 140;
        });
    if (!inCallViewerExpanded && callEl) {
        inCallViewerExpanded = true;
        if (window.getComputedStyle(callEl).position === "static") {
            callEl.style.position = "relative";
        }
        inCallViewerRoot.classList.remove("floating");
        inCallViewerRoot.classList.add("expanded");
        callEl.appendChild(inCallViewerRoot);
    } else if (inCallViewerExpanded && inCallViewerTile && document.body.contains(inCallViewerTile)) {
        inCallViewerExpanded = false;
        inCallViewerRoot.classList.remove("expanded");
        inCallViewerTile.appendChild(inCallViewerRoot);
    } else {
        inCallViewerExpanded = false;
        inCallViewerRoot.classList.remove("expanded");
    }
}

function closeInCallViewer() {
    irohOpenSeq++;
    if (activeIrohWatchSessionId) {
        const sid = activeIrohWatchSessionId;
        activeIrohWatchSessionId = null;
        const native = getNative();
        if (typeof native?.stopIrohWatch === "function") {
            void native.stopIrohWatch(sid).catch(() => {});
        }
    }
    if (inCallViewerKeyHandler) {
        window.removeEventListener("keydown", inCallViewerKeyHandler, true);
        inCallViewerKeyHandler = null;
    }
    if (ownedClipSessions.size > 0) {
        const native = getNative();
        for (const sid of Array.from(ownedClipSessions)) {
            ownedClipSessions.delete(sid);
            if (typeof native?.clipSessionCleanup === "function") {
                void native.clipSessionCleanup(sid).catch(() => {});
            }
        }
    }
    if (inCallViewerRoot) {
        const iframe = inCallViewerRoot.querySelector("iframe");
        if (iframe) iframe.src = "about:blank";
        inCallViewerRoot.remove();
        inCallViewerRoot = null;
    }
    inCallViewerUrl = null;
    inCallViewerTile = null;
    inCallViewerExpanded = false;
}

function buildEmbedWatchUrl(rawUrl: string): string {
    try {
        const u = new URL(rawUrl);
        if (!u.searchParams.has("name")) {
            const me = UserStore.getCurrentUser();
            const myName = me?.globalName || me?.username || "";
            if (myName) u.searchParams.set("name", myName);
        }
        if (settings.store.clipsEnabled) {
            u.searchParams.set("clips", "1");
            u.searchParams.set("clipSec", String(settings.store.clipDurationSec || "60"));
            u.searchParams.set("clipRam", String(settings.store.clipRamLimitMb || "300"));
            u.searchParams.set("clipSpill", settings.store.clipDiskSpill === false ? "0" : "1");
        }
        return u.toString();
    } catch {
        return rawUrl;
    }
}

function openInCallViewer(
    watchUrl: string,
    hostName?: string,
    requiredChannelId?: string | null,
    anchorTile?: HTMLElement | null
) {
    if (isBadTunnelHost(watchUrl)) {
        showToast("Enlace inválido (api.trycloudflare.com). Dile al host que actualice ScreenShare Enhanced y reinicie la transmisión.");
        return;
    }

    // Enforce same-call gate for viewers (host testing their own active stream can always open it)
    const isOwnStream = Boolean(activeShare?.room?.watchUrl && activeShare.room.watchUrl === watchUrl);
    if (!isOwnStream && requiredChannelId) {
        try {
            const SelectedChannelStore = getCommonStore("SelectedChannelStore");
            const ChannelStore = getCommonStore("ChannelStore");
            const ch = ChannelStore?.getChannel?.(requiredChannelId);
            const currentVoiceId = SelectedChannelStore?.getVoiceChannelId?.() || null;
            const isCallChannel = ch && (ch.type === 2 || ch.type === 13 || ch.type === 1 || ch.type === 3);
            if (isCallChannel && currentVoiceId !== String(requiredChannelId)) {
                showToast("Únete primero a la llamada para ver esta transmisión.");
                const path = ch.guild_id
                    ? `/channels/${ch.guild_id}/${ch.id}`
                    : `/channels/@me/${ch.id}`;
                window.history.pushState(null, "", path);
                window.dispatchEvent(new PopStateEvent("popstate"));
                return;
            }
        } catch {}
    }

    // Toggle off if clicking the same active viewer
    if (inCallViewerUrl === watchUrl && inCallViewerRoot) {
        closeInCallViewer();
        return;
    }

    closeInCallViewer();
    logDiag(`openInCallViewer host=${hostName || "?"} hasTile=${Boolean(anchorTile)} url=${watchUrl.split("?")[0]}`);

    // Prefer mounting right inside the friend's participant tile (never blocks the whole call!)
    let targetTile: HTMLElement | null = anchorTile || null;
    if (!targetTile && hostName) {
        const callEl = Array.from(document.querySelectorAll<HTMLElement>('[class*="callContainer_"]'))
            .find(el => {
                const r = el.getBoundingClientRect();
                return r.width >= 200 && r.height >= 140;
            });
        if (callEl) targetTile = findParticipantTile(callEl, "", hostName);
    }

    const viewer = document.createElement("div");
    viewer.className = targetTile ? "sse-incall-viewer" : "sse-incall-viewer floating";
    viewer.title = "Clic para maximizar/restaurar • Esc para cerrar";
    viewer.onclick = () => toggleInCallViewerExpand();

    const iframe = document.createElement("iframe");
    iframe.className = "sse-incall-iframe";
    iframe.setAttribute("allow", "autoplay; fullscreen; display-capture; microphone");
    iframe.setAttribute("referrerpolicy", "no-referrer");

    viewer.appendChild(iframe);

    if (targetTile) {
        if (window.getComputedStyle(targetTile).position === "static") {
            targetTile.style.position = "relative";
        }
        targetTile.appendChild(viewer);
    } else {
        document.body.appendChild(viewer);
    }
    inCallViewerRoot = viewer;
    inCallViewerUrl = watchUrl;
    inCallViewerTile = targetTile;
    inCallViewerExpanded = false;

    const myOpenSeq = ++irohOpenSeq;
    const native = getNative();
    const baseEmbed = buildEmbedWatchUrl(watchUrl);
    if (typeof native?.startIrohWatch === "function") {
        const me = UserStore.getCurrentUser();
        const myName = me?.globalName || me?.username || "Espectador";
        void native.startIrohWatch(watchUrl, myName)
            .then(res => {
                if (irohOpenSeq !== myOpenSeq || inCallViewerRoot !== viewer) {
                    if (res?.sessionId) void native.stopIrohWatch?.(res.sessionId).catch(() => {});
                    return;
                }
                if (res?.ok && res.wsUrl && res.sessionId) {
                    activeIrohWatchSessionId = res.sessionId;
                    const u = new URL(baseEmbed);
                    u.searchParams.set("irohWs", res.wsUrl);
                    logDiag(`iroh watch connected mode=${res.mode || "?"} rtt=${res.rttMs ?? "-"}ms`);
                    iframe.src = u.toString();
                } else {
                    logDiag(`iroh watch unavailable (${res?.error || "unknown"}); falling back to WebRTC`);
                    iframe.src = baseEmbed;
                }
            })
            .catch(err => {
                if (irohOpenSeq !== myOpenSeq || inCallViewerRoot !== viewer) return;
                logDiag(`iroh watch error (${err?.message || err}); falling back to WebRTC`);
                iframe.src = baseEmbed;
            });
    } else {
        iframe.src = baseEmbed;
    }

    inCallViewerKeyHandler = ev => {
        if (ev.key === "Escape") {
            closeInCallViewer();
        }
    };
    window.addEventListener("keydown", inCallViewerKeyHandler, true);
}

function openExternalStreamUrl(watchUrl: string) {
    if (isBadTunnelHost(watchUrl)) {
        showToast("Enlace inválido (api.trycloudflare.com). Dile al host que actualice ScreenShare Enhanced y reinicie la transmisión.");
        return;
    }
    const native = getNative();
    if (typeof native?.openExternalUrl === "function") {
        void native.openExternalUrl(watchUrl).catch(() => {
            try { window.open(watchUrl, "_blank", "noopener,noreferrer"); } catch {}
        });
    } else {
        try { window.open(watchUrl, "_blank", "noopener,noreferrer"); } catch {}
    }
}

function openStreamUrl(watchUrl: string, requiredChannelId?: string | null, hostName?: string, preferExternal = false) {
    if (preferExternal) {
        openExternalStreamUrl(watchUrl);
        return;
    }
    openInCallViewer(watchUrl, hostName, requiredChannelId);
}

function clearChatInviteCards() {
    document.querySelectorAll(".sse-chat-card").forEach(el => el.remove());
    document.querySelectorAll('[data-sse-clickable-embed="1"]').forEach(el => {
        el.removeAttribute("data-sse-clickable-embed");
    });
    document.querySelectorAll('[data-sse-dup-link="1"]').forEach(el => {
        el.removeAttribute("data-sse-dup-link");
    });
}

function syncChatInviteCards() {
    const links = Array.from(document.querySelectorAll<HTMLAnchorElement>('a[href*="/watch?room="]'));
    for (const link of links) {
        if (link.closest(".sse-chat-card")) continue;
        const watchUrl = link.getAttribute("href") || link.href || "";
        if (!SSE_WATCH_URL_RE.test(watchUrl)) continue;

        const msgEl = link.closest<HTMLElement>('[id^="chat-messages-"], [class*="messageListItem_"], [class*="contents_"]');
        if (!msgEl) continue;
        const msgIdMatch = (msgEl.id || "").match(/^chat-messages-(\d+)-\d+/);
        const msgChannelId = msgIdMatch ? msgIdMatch[1] : (getCurrentChannel()?.id || null);

        const contentLine = link.closest<HTMLElement>('[class*="messageContent_"]') || link.parentElement;

        const nativeEmbed = msgEl.querySelector<HTMLElement>('[class*="embedFull_"], article[class*="embed_"]');
        if (nativeEmbed) {
            // Discord already unfurled the native golden embed — remove any fallback card to avoid duplicates!
            msgEl.querySelector(".sse-chat-card")?.remove();
            // Keep top text link VISIBLE & clickable so macOS/browser fallback is always one click away!
            if (link.getAttribute("data-sse-clickable-link") !== "1") {
                link.setAttribute("data-sse-clickable-link", "1");
                link.addEventListener("click", ev => {
                    ev.preventDefault();
                    ev.stopPropagation();
                    openExternalStreamUrl(watchUrl);
                }, true);
            }

            // Make the native embed preview image reliably open the stream in the browser (works on macOS + Windows)!
            const imgTargets = Array.from(nativeEmbed.querySelectorAll<HTMLElement>('a[class*="imageWrapper_"], div[class*="imageWrapper_"], img'));
            for (const target of imgTargets) {
                if (target.getAttribute("data-sse-clickable-embed") === "1") continue;
                target.setAttribute("data-sse-clickable-embed", "1");
                target.title = "Clic para abrir la transmisión en el navegador";
                target.addEventListener("click", ev => {
                    ev.preventDefault();
                    ev.stopPropagation();
                    ev.stopImmediatePropagation?.();
                    openExternalStreamUrl(watchUrl);
                }, true);
            }
            continue;
        }

        // Native embed did NOT unfurl (e.g. Discordbot missed fresh trycloudflare DNS) — render matching golden card!
        // Keep the top link visible and clickable as well!
        if (link.getAttribute("data-sse-clickable-link") !== "1") {
            link.setAttribute("data-sse-clickable-link", "1");
            link.addEventListener("click", ev => {
                ev.preventDefault();
                ev.stopPropagation();
                openExternalStreamUrl(watchUrl);
            }, true);
        }
        const existingCard = msgEl.querySelector<HTMLElement>(".sse-chat-card");
        if (existingCard && existingCard.getAttribute("data-sse-watch-url") === watchUrl) {
            continue;
        }
        existingCard?.remove();

        const linkLabel = (link.textContent || "Ver transmisión").trim();
        const card = document.createElement("div");
        card.className = "sse-chat-card";
        card.setAttribute("data-sse-watch-url", watchUrl);

        const titleEl = document.createElement("a");
        titleEl.className = "sse-chat-card-title";
        titleEl.href = watchUrl;
        titleEl.target = "_blank";
        titleEl.rel = "noopener noreferrer";
        titleEl.textContent = linkLabel;
        titleEl.onclick = ev => {
            ev.preventDefault();
            ev.stopPropagation();
            openExternalStreamUrl(watchUrl);
        };

        const descEl = document.createElement("div");
        descEl.className = "sse-chat-card-desc";
        descEl.textContent = "En directo • P2P Directo • Clic en la imagen para abrir";

        const previewBtn = document.createElement("a");
        previewBtn.className = "sse-chat-card-preview";
        previewBtn.href = watchUrl;
        previewBtn.target = "_blank";
        previewBtn.rel = "noopener noreferrer";
        previewBtn.onclick = ev => {
            ev.preventDefault();
            ev.stopPropagation();
            openExternalStreamUrl(watchUrl);
        };

        const previewUrl = buildPreviewUrlFromWatch(watchUrl);
        if (previewUrl) {
            const img = document.createElement("img");
            img.className = "sse-chat-card-img";
            img.src = previewUrl;
            img.alt = linkLabel;
            img.onerror = () => { img.style.display = "none"; };
            previewBtn.appendChild(img);
        }

        const hover = document.createElement("div");
        hover.className = "sse-chat-card-hover";
        hover.innerHTML = `<span class="sse-chat-card-cta">${SHARE_MONITOR_CUTOUT_SVG}<span>Ver directo</span></span>`;
        previewBtn.appendChild(hover);

        card.append(titleEl, descEl, previewBtn);

        const insertHost = link.closest<HTMLElement>('[class*="messageContent_"]') || link.parentElement;
        if (insertHost?.parentElement) {
            insertHost.parentElement.insertBefore(card, insertHost.nextSibling);
        } else {
            msgEl.appendChild(card);
        }
    }
}

/* === Native Call-Tile Join Widget (CinemaCord participant-tile strategy) === */
const SSE_WATCH_URL_RE = /https?:\/\/[^\s)>"']+\/watch\?[^\s)>"']*room=[A-Za-z0-9]+[^\s)>"']*token=[A-Za-z0-9]+/i;

interface DiscoveredShare {
    userId: string;
    name: string;
    watchUrl: string;
    isSelf: boolean;
}

function getCommonStore(name: string): any {
    const w = window as any;
    return w.Vencord?.Webpack?.Common?.[name] || null;
}

function getTopVisibleCallTiles(callEl: HTMLElement): HTMLElement[] {
    const cr = callEl.getBoundingClientRect();
    const tiles = Array.from(callEl.querySelectorAll('[class*="tile_"], [class*="participant_"], [class*="tileChild_"]')) as HTMLElement[];
    const visibleTiles = tiles.filter(el => {
        if (el.closest('[class*="bottomControls_"]') || el.closest(".sse-tile-overlay")) return false;
        const r = el.getBoundingClientRect();
        if (r.width < 48 || r.height < 40) return false;
        const w = Math.min(r.right, cr.right) - Math.max(r.left, cr.left);
        const h = Math.min(r.bottom, cr.bottom) - Math.max(r.top, cr.top);
        return w >= 36 && h >= 28;
    });
    const visibleSet = new Set(visibleTiles);
    return visibleTiles.filter(el => {
        let p = el.parentElement;
        while (p && p !== callEl) {
            if (visibleSet.has(p)) return false;
            p = p.parentElement;
        }
        return true;
    });
}

function findParticipantTile(callEl: HTMLElement, userId: string, displayName: string): HTMLElement | null {
    const topTiles = getTopVisibleCallTiles(callEl);
    if (!topTiles.length) return null;
    const callRect = callEl.getBoundingClientRect();

    const pickLargest = (list: HTMLElement[]) => {
        let best: HTMLElement | null = null;
        let bestArea = 0;
        for (const tile of list) {
            const r = tile.getBoundingClientRect();
            const w = Math.min(r.right, callRect.right) - Math.max(r.left, callRect.left);
            const h = Math.min(r.bottom, callRect.bottom) - Math.max(r.top, callRect.top);
            const area = Math.max(0, w) * Math.max(0, h);
            if (area > bestArea) { best = tile; bestArea = area; }
        }
        return best;
    };

    if (userId) {
        const idMatches = topTiles.filter(tile => {
            if (tile.getAttribute("data-user-id") === userId) return true;
            if (Array.from(tile.querySelectorAll("img")).some(img => {
                const src = String(img.getAttribute("src") || img.src || "");
                return src.includes(`/${userId}/`) || src.includes(`avatars/${userId}`);
            })) return true;
            return Array.from(tile.querySelectorAll("[style]")).some(el => {
                const st = el.getAttribute("style") || "";
                return st.includes(`/${userId}/`) || st.includes(`avatars/${userId}`);
            });
        });
        const bestId = pickLargest(idMatches);
        if (bestId) return bestId;
    }

    const name = displayName.trim().toLowerCase();
    if (name) {
        const nameMatches = topTiles.filter(tile => {
            const aria = String(tile.getAttribute("aria-label") || "").trim().toLowerCase();
            if (aria && (aria === name || aria.includes(name))) return true;
            return Array.from(tile.querySelectorAll('[class*="overlayTitleText_"], [class*="overlayTitle_"], [class*="title_"], [class*="name_"]'))
                .some(el => {
                    const t = String(el.textContent || "").trim().toLowerCase();
                    return t && (t === name || t.includes(name));
                });
        });
        const bestName = pickLargest(nameMatches);
        if (bestName) return bestName;
    }

    return topTiles.length === 1 && userId === String(UserStore.getCurrentUser()?.id || "")
        ? topTiles[0]
        : null;
}

function discoverActiveShares(): DiscoveredShare[] {
    const out = new Map<string, DiscoveredShare>();
    const me = UserStore.getCurrentUser();
    const myId = String(me?.id || "");
    const myName = me?.globalName || me?.username || "Host";

    if (activeShare?.room?.watchUrl && myId) {
        out.set(myId, {
            userId: myId,
            name: myName,
            watchUrl: activeShare.room.watchUrl,
            isSelf: true
        });
    }

    try {
        const MessageStore = getCommonStore("MessageStore");
        const SelectedChannelStore = getCommonStore("SelectedChannelStore");
        const chId = SelectedChannelStore?.getVoiceChannelId?.() || getCurrentChannel()?.id || null;
        if (MessageStore?.getMessages && chId) {
            const collection = MessageStore.getMessages(chId);
            const arr: any[] = typeof collection?.toArray === "function"
                ? collection.toArray()
                : Array.isArray(collection?._array)
                    ? collection._array
                    : [];
            // Scan newest first; check latest invite per author within last 2h AND verify it is actually live!
            const cutoff = Date.now() - 2 * 3600 * 1000;
            const seenAuthors = new Set<string>();
            for (let i = arr.length - 1; i >= 0; i--) {
                const m = arr[i];
                const authorId = String(m?.author?.id || "");
                if (!authorId || out.has(authorId) || seenAuthors.has(authorId)) continue;
                const ts = m?.timestamp ? new Date(m.timestamp).getTime() : Date.now();
                if (ts < cutoff) break;
                const match = String(m?.content || "").match(SSE_WATCH_URL_RE);
                if (match) {
                    seenAuthors.add(authorId);
                    const url = match[0];
                    if (checkRoomAlive(url)) {
                        out.set(authorId, {
                            userId: authorId,
                            name: m?.author?.globalName || m?.author?.username || "Usuario",
                            watchUrl: url,
                            isSelf: authorId === myId
                        });
                    }
                }
            }
        }
    } catch {}

    return Array.from(out.values());
}

function clearCallTileShareWidgets() {
    document.querySelectorAll(".sse-tile-overlay").forEach(el => el.remove());
    document.querySelectorAll('[data-sse-tile-host="1"]').forEach(el => {
        el.removeAttribute("data-sse-tile-host");
        el.removeAttribute("data-sse-tile-url");
    });
}

function syncCallTileShareWidgets() {
    const callEl = Array.from(document.querySelectorAll<HTMLElement>('[class*="callContainer_"]'))
        .find(el => {
            const r = el.getBoundingClientRect();
            return r.width >= 200 && r.height >= 140;
        });
    if (!callEl) {
        clearCallTileShareWidgets();
        return;
    }

    const shares = discoverActiveShares();
    const activeTiles = new Set<HTMLElement>();

    for (const share of shares) {
        const tile = findParticipantTile(callEl, share.userId, share.name);
        if (!tile) continue;
        activeTiles.add(tile);

        const existing = tile.querySelector<HTMLElement>(".sse-tile-overlay");
        if (existing && tile.getAttribute("data-sse-tile-url") === share.watchUrl) {
            continue;
        }
        existing?.remove();

        tile.setAttribute("data-sse-tile-host", "1");
        tile.setAttribute("data-sse-tile-url", share.watchUrl);

        const overlay = document.createElement("div");
        overlay.className = "sse-tile-overlay";

        const pill = document.createElement("div");
        pill.className = "sse-tile-live-pill";
        pill.innerHTML = `<span class="sse-tile-live-dot"></span><span>EN VIVO</span>`;
        overlay.appendChild(pill);

        if (!share.isSelf) {
            const joinBtn = document.createElement("button");
            joinBtn.type = "button";
            joinBtn.className = "sse-tile-join-btn";
            joinBtn.innerHTML = `${SHARE_MONITOR_CUTOUT_SVG}<span>Ver directo</span>`;
            joinBtn.onclick = e => {
                e.preventDefault();
                e.stopPropagation();
                const voiceId = getCommonStore("SelectedChannelStore")?.getVoiceChannelId?.() || null;
                openInCallViewer(share.watchUrl, share.name, voiceId, tile);
            };
            overlay.appendChild(joinBtn);
        }

        tile.appendChild(overlay);
    }

    document.querySelectorAll<HTMLElement>('[data-sse-tile-host="1"]').forEach(el => {
        if (!activeTiles.has(el)) {
            el.querySelector(".sse-tile-overlay")?.remove();
            el.removeAttribute("data-sse-tile-host");
            el.removeAttribute("data-sse-tile-url");
        }
    });
}

export default definePlugin({
    name: "ScreenShareEnhanced",
    description:
        "Compartir pantalla P2P de alta calidad y bajo consumo impulsado por su propia tecnología WebRTC nativa y audio WASAPI aislado (sin eco de Discord). No utiliza las APIs ni los servidores de streaming de Discord. Compatible como módulo activable junto a CinemaCord.",
    authors: [{ name: "SavinCord", id: 0n }],
    settings,

    start() {
        injectVoiceCallBarButton();
        domObserver = new MutationObserver(scheduleDomSync);
        domObserver.observe(document.body, { childList: true, subtree: true });
        if (liveCheckTimer === null) {
            liveCheckTimer = window.setInterval(() => {
                if (document.querySelector('[class*="callContainer_"]')) {
                    syncCallTileShareWidgets();
                }
            }, 3_000);
        }
        if (!viewerDiagMsgHandler) {
            viewerDiagMsgHandler = ev => {
                const type = ev?.data?.type;
                if (type === "sse-viewer-diag" && ev.data.diag) {
                    logDiag(`viewer-diag host="${ev.data.host || "?"}" ${JSON.stringify(ev.data.diag)}`);
                } else if (type === "sse-toggle-expand") {
                    toggleInCallViewerExpand();
                } else if (type === "sse-stream-ended") {
                    logDiag(`stream-ended received host="${ev.data.host || "?"}" reason=${ev.data.reason || "?"}`);
                    if (inCallViewerUrl) {
                        roomLiveCache.set(inCallViewerUrl, { alive: false, checkedAt: Date.now(), pending: false });
                    }
                    closeInCallViewer();
                    scheduleDomSync();
                } else if (typeof type === "string" && type.startsWith("sse-clip-") && ev.data?.reqId) {
                    const viewerIframe = inCallViewerRoot?.querySelector("iframe");
                    if (!viewerIframe || ev.source !== viewerIframe.contentWindow) return;
                    const srcWin = ev.source as Window | null;
                    const reply = (result: any) => {
                        try {
                            srcWin?.postMessage({ type: "sse-clip-reply", reqId: ev.data.reqId, result }, "*");
                        } catch {}
                    };
                    const native = getNative();
                    if (!native) {
                        reply({ ok: false, error: "native_unavailable" });
                        return;
                    }
                    if (type === "sse-clip-init" && typeof native.clipSessionInit === "function") {
                        const sid = String(ev.data.sessionId || "").trim();
                        if (!/^[a-zA-Z0-9_-]{4,64}$/.test(sid)) { reply({ ok: false, error: "invalid_session" }); return; }
                        ownedClipSessions.add(sid);
                        void native.clipSessionInit(sid).then(reply).catch(() => reply({ ok: false }));
                    } else if (type === "sse-clip-spill" && typeof native.clipSpillChunk === "function") {
                        const sid = String(ev.data.sessionId || "").trim();
                        if (!ownedClipSessions.has(sid)) { reply({ ok: false, error: "unowned_session" }); return; }
                        const data = ev.data.data instanceof ArrayBuffer ? new Uint8Array(ev.data.data) : ev.data.data;
                        void native.clipSpillChunk(sid, ev.data.chunkId, data).then(reply).catch(() => reply({ ok: false }));
                    } else if (type === "sse-clip-delete" && typeof native.clipDeleteChunk === "function") {
                        const sid = String(ev.data.sessionId || "").trim();
                        if (!ownedClipSessions.has(sid)) { reply({ ok: false, error: "unowned_session" }); return; }
                        void native.clipDeleteChunk(sid, ev.data.chunkId).then(reply).catch(() => reply({ ok: false }));
                    } else if (type === "sse-clip-save" && typeof native.clipSaveAssembled === "function") {
                        const sid = String(ev.data.sessionId || "").trim();
                        const parts = Array.isArray(ev.data.parts) ? ev.data.parts : [];
                        const needsDisk = parts.some((p: any) => p?.kind === "disk");
                        if (!/^[a-zA-Z0-9_-]{4,64}$/.test(sid) || (needsDisk && !ownedClipSessions.has(sid))) {
                            reply({ ok: false, error: "unowned_session" });
                            return;
                        }
                        void native.clipSaveAssembled({
                            sessionId: sid,
                            hostName: ev.data.hostName,
                            ext: ev.data.ext,
                            format: ev.data.format,
                            baseTimecodeMs: ev.data.baseTimecodeMs,
                            videoWidth: ev.data.videoWidth,
                            videoHeight: ev.data.videoHeight,
                            initBytes: ev.data.initBytes,
                            parts
                        }).then((res: any) => {
                            if (res?.ok && res?.path) {
                                showToast(`Clip guardado: ${res.path}`);
                            }
                            reply(res);
                        }).catch(() => reply({ ok: false }));
                    } else if (type === "sse-clip-cleanup" && typeof native.clipSessionCleanup === "function") {
                        const sid = String(ev.data.sessionId || "").trim();
                        if (!ownedClipSessions.has(sid)) { reply({ ok: false, error: "unowned_session" }); return; }
                        ownedClipSessions.delete(sid);
                        void native.clipSessionCleanup(sid).then(reply).catch(() => reply({ ok: false }));
                    } else if (type === "sse-clip-open-folder" && typeof native.clipOpenFolder === "function") {
                        void native.clipOpenFolder().then(reply).catch(() => reply({ ok: false }));
                    } else {
                        reply({ ok: false, error: "unsupported" });
                    }
                }
            };
            window.addEventListener("message", viewerDiagMsgHandler);
        }
        logDiag("Plugin started");
        // Pre-warm a verified Cloudflare Quick Tunnel in the background so the first share starts in <1s.
        if (prewarmStartTimer !== null) {
            window.clearTimeout(prewarmStartTimer);
        }
        prewarmStartTimer = window.setTimeout(() => {
            prewarmStartTimer = null;
            const shouldPrewarm =
                Boolean(settings.store.autoTunnel) &&
                !String(settings.store.customWatchBaseUrl || "").trim() &&
                !String(settings.store.customSignalingUrl || "").trim();
            if (!shouldPrewarm) return;
            const native = getNative();
            if (typeof native?.prewarmTunnel === "function") {
                void native.prewarmTunnel().catch(() => {});
            }
        }, 1200);
        console.log("[ScreenShareEnhanced] Botón dorado Enhanced activo.");
    },

    stop() {
        if (domObserver) {
            domObserver.disconnect();
            domObserver = null;
        }
        if (viewerDiagMsgHandler) {
            window.removeEventListener("message", viewerDiagMsgHandler);
            viewerDiagMsgHandler = null;
        }
        if (liveCheckTimer !== null) {
            window.clearInterval(liveCheckTimer);
            liveCheckTimer = null;
        }
        if (prewarmStartTimer !== null) {
            window.clearTimeout(prewarmStartTimer);
            prewarmStartTimer = null;
        }
        if (domSyncTimer !== null) {
            window.clearTimeout(domSyncTimer);
            domSyncTimer = null;
        }
        closeEnhancedPickerModal();
        closeInCallViewer();
        clearCallTileShareWidgets();
        clearChatInviteCards();
        clearRichPresence();
        removeInjectedButtons();
        void stopActiveShare();
        const native = getNative();
        if (native) {
            void native.stopDaemon().catch(() => {});
        }
        console.log("[ScreenShareEnhanced] Módulo detenido y recursos liberados.");
    }
});
