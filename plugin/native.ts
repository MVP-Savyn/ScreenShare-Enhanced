import { ConnectSrc, CspPolicies, ImageAndMediaSrc } from "@main/csp";
import { app, BrowserWindow, desktopCapturer, shell, systemPreferences, type IpcMainInvokeEvent } from "electron";
import { spawn, type ChildProcess } from "node:child_process";
import { execFile } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
import {
    cleanupAllClipSessions,
    cleanupClipSession,
    deleteClipChunk,
    getClipOutputDir,
    initClipSession,
    saveAssembledClip,
    spillClipChunk,
    type ClipSavePayload,
    type ClipSaveResult,
    type ClipSpillResult
} from "./clipSpool.ts";
import type { AudioStatus, AudioTarget, DaemonSessionInfo, NativeCaptureSource, RoomInfo, SystemCapabilities } from "./types.ts";

// Extend CSP additively so local daemon WS/HTTP and Cloudflare Quick Tunnel signaling & in-call iframes work cleanly
CspPolicies["http://127.0.0.1:*"] = [...ConnectSrc, "frame-src"];
CspPolicies["ws://127.0.0.1:*"] = ConnectSrc;
CspPolicies["https://*.trycloudflare.com"] = [...ConnectSrc, ...ImageAndMediaSrc, "frame-src"];
CspPolicies["wss://*.trycloudflare.com"] = ConnectSrc;

function registerConfiguredSelfHostCsp(): void {
    const candidates: string[] = [];
    const appData = process.env.APPDATA || path.join(os.homedir(), ".config");
    for (const root of ["Vencord", "Equicord", "SuperCord"]) {
        candidates.push(path.join(appData, root, "settings", "settings.json"));
    }
    for (const file of candidates) {
        try {
            if (!fs.existsSync(file)) continue;
            const json = JSON.parse(fs.readFileSync(file, "utf8"));
            const s = json?.plugins?.ScreenShareEnhanced;
            if (!s) continue;
            for (const raw of [s.customSignalingUrl, s.customWatchBaseUrl, s.customSfuUrl]) {
                const val = String(raw || "").trim();
                if (!val) continue;
                try {
                    const u = new URL(val);
                    if (u.protocol === "https:" || u.protocol === "http:") {
                        CspPolicies[u.origin] = [...ConnectSrc, ...ImageAndMediaSrc, "frame-src"];
                        const wsProto = u.protocol === "https:" ? "wss:" : "ws:";
                        CspPolicies[`${wsProto}//${u.host}`] = ConnectSrc;
                    } else if (u.protocol === "wss:" || u.protocol === "ws:") {
                        CspPolicies[u.origin] = ConnectSrc;
                        const httpProto = u.protocol === "wss:" ? "https:" : "http:";
                        CspPolicies[`${httpProto}//${u.host}`] = [...ConnectSrc, ...ImageAndMediaSrc, "frame-src"];
                    }
                } catch {}
            }
        } catch {}
    }
}
registerConfiguredSelfHostCsp();

interface DaemonHandle {
    child: ChildProcess;
    info: DaemonSessionInfo;
}

let daemonHandle: DaemonHandle | null = null;
let daemonStartPromise: Promise<DaemonSessionInfo> | null = null;
let pipWindow: BrowserWindow | null = null;

interface SourcesCachePayload {
    sources: NativeCaptureSource[];
    discordPid: number;
    processLoopbackSupported: boolean;
    cached?: boolean;
}
let cachedCapabilities: { data: SystemCapabilities; at: number } | null = null;
let cachedSources: { data: SourcesCachePayload; at: number } | null = null;
let sourcesInFlight: Promise<SourcesCachePayload> | null = null;
let cachedFirewallStatus: { allowed: boolean; at: number; bin: string } | null = null;
const CAPS_CACHE_TTL_MS = 5 * 60 * 1000;
const SOURCES_FRESH_TTL_MS = 12 * 1000;
const FIREWALL_CACHE_TTL_MS = 30 * 1000;

function resetNativeCaches(): void {
    cachedCapabilities = null;
    cachedSources = null;
    sourcesInFlight = null;
}

function resolveDiagnosticLogPath(): string {
    const home = app.getPath("home");
    let base: string;
    if (process.platform === "win32") {
        base = path.join(process.env.LOCALAPPDATA || path.join(home, "AppData", "Local"), "ScreenShareEnhanced");
    } else if (process.platform === "darwin") {
        base = path.join(home, "Library", "Application Support", "ScreenShareEnhanced");
    } else {
        base = path.join(process.env.XDG_DATA_HOME || path.join(home, ".local", "share"), "ScreenShareEnhanced");
    }
    return path.join(base, "logs", "screenshare.log");
}

function writeLogLine(tag: string, line: string): void {
    const cleaned = String(line || "").trim();
    if (!cleaned) return;
    try {
        const logPath = resolveDiagnosticLogPath();
        fs.mkdirSync(path.dirname(logPath), { recursive: true });
        try {
            const st = fs.statSync(logPath);
            if (st.size > 2 * 1024 * 1024) {
                fs.renameSync(logPath, `${logPath}.old`);
            }
        } catch {}
        const ts = new Date().toISOString();
        fs.appendFileSync(logPath, `[${ts}] [${tag}] ${cleaned}\n`, "utf8");
    } catch {}
}

export async function getDiagnosticLogPath(_ev: IpcMainInvokeEvent): Promise<{ path: string }> {
    return { path: resolveDiagnosticLogPath() };
}

export async function appendDiagnosticLog(_ev: IpcMainInvokeEvent, line: string): Promise<{ ok: boolean }> {
    writeLogLine("UI", line);
    return { ok: true };
}

/**
 * Checks whether a remote ScreenShare Enhanced room URL is currently live from the Electron main process
 * (avoids renderer CORS/CSP issues on macOS/Linux/Windows and responds fast).
 */
export async function checkRoomAlive(_ev: IpcMainInvokeEvent, watchUrl: string): Promise<{ alive: boolean; status: number }> {
    try {
        const u = new URL(watchUrl);
        if (u.protocol !== "https:" && u.protocol !== "http:") return { alive: false, status: 0 };
        const room = u.searchParams.get("room") || "";
        const token = u.searchParams.get("token") || "";
        if (!room || !token) return { alive: false, status: 0 };

        const ctrl = new AbortController();
        const timer = setTimeout(() => ctrl.abort(), 4_500);
        try {
            const res = await fetch(
                `${u.origin}/api/room-alive?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}`,
                { method: "GET", signal: ctrl.signal }
            );
            if (res.ok) {
                const json: any = await res.json().catch(() => null);
                return { alive: json?.alive === true, status: res.status };
            }
            if (res.status === 404) {
                const text = await res.text().catch(() => "");
                if (!text.includes('"alive"')) {
                    const prev = await fetch(
                        `${u.origin}/preview.jpg?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}`,
                        { method: "GET", signal: ctrl.signal }
                    );
                    return { alive: prev.ok, status: prev.status };
                }
            }
            return { alive: false, status: res.status };
        } finally {
            clearTimeout(timer);
        }
    } catch {
        return { alive: false, status: 0 };
    }
}

function resolveDaemonBinary(): string | null {
    const exe = process.platform === "win32" ? "screenshare-daemon.exe" : "screenshare-daemon";
    const home = app.getPath("home");
    const candidates: string[] = [path.join(__dirname, "bin", exe)];
    if (process.platform === "win32") {
        const localAppData = process.env.LOCALAPPDATA || path.join(home, "AppData", "Local");
        candidates.push(
            path.join(localAppData, "ScreenShareEnhanced", "addon-dist", "bin", exe),
            path.join(localAppData, "ScreenShareEnhanced", "bin", exe),
            path.join(localAppData, "CinemaCord", "bin", exe)
        );
    } else if (process.platform === "darwin") {
        const appSupport = path.join(home, "Library", "Application Support");
        candidates.push(
            path.join(appSupport, "ScreenShareEnhanced", "addon-dist", "bin", exe),
            path.join(appSupport, "ScreenShareEnhanced", "bin", exe),
            path.join(appSupport, "CinemaCord", "bin", exe)
        );
    } else {
        const xdgData = process.env.XDG_DATA_HOME || path.join(home, ".local", "share");
        candidates.push(
            path.join(xdgData, "ScreenShareEnhanced", "addon-dist", "bin", exe),
            path.join(xdgData, "ScreenShareEnhanced", "bin", exe),
            path.join(xdgData, "CinemaCord", "bin", exe)
        );
    }
    candidates.push(
        path.resolve(__dirname, "..", "daemon", "target", "release", exe),
        path.resolve(__dirname, "..", "daemon", "target", "debug", exe)
    );
    for (const c of candidates) {
        try {
            if (fs.existsSync(c)) return c;
        } catch {}
    }
    return null;
}

async function ensureDaemon(): Promise<DaemonSessionInfo> {
    if (daemonHandle && !daemonHandle.child.killed && daemonHandle.child.exitCode === null) {
        return daemonHandle.info;
    }
    if (daemonStartPromise) return daemonStartPromise;

    daemonStartPromise = (async () => {
        const bin = resolveDaemonBinary();
        if (!bin) {
            throw new Error(
                "No se encontró screenshare-daemon. Compila con `npm run build:daemon` o reinstala el módulo en CinemaCord."
            );
        }

        const token = crypto.randomBytes(32).toString("hex");
        const child = spawn(
            bin,
            ["--port", "0", "--control-port", "0", "--parent-pid", String(process.pid)],
            {
                env: {
                    ...process.env,
                    SCREENSHARE_DAEMON_TOKEN: token
                },
                stdio: ["pipe", "pipe", "pipe"],
                windowsHide: true
            }
        );

        const readyInfo = await new Promise<DaemonSessionInfo>((resolve, reject) => {
            let stdoutBuf = "";
            let stderrBuf = "";
            let settled = false;
            writeLogLine("DAEMON", `Starting ${bin} (pid_parent=${process.pid})`);
            const timer = setTimeout(() => {
                if (!settled) {
                    settled = true;
                    writeLogLine("DAEMON", "Startup timeout (10s)");
                    try { child.kill(); } catch {}
                    reject(new Error("Tiempo de espera agotado iniciando screenshare-daemon."));
                }
            }, 10_000);

            child.stderr?.on("data", chunk => {
                stderrBuf += String(chunk);
                const lines = stderrBuf.split(/\r?\n/);
                stderrBuf = lines.pop() || "";
                for (const ln of lines) writeLogLine("DAEMON", ln);
            });

            child.stdout?.on("data", chunk => {
                stdoutBuf += String(chunk);
                const nl = stdoutBuf.indexOf("\n");
                if (nl >= 0 && !settled) {
                    const line = stdoutBuf.slice(0, nl).trim();
                    writeLogLine("DAEMON-OUT", line);
                    try {
                        const parsed = JSON.parse(line);
                        if (parsed && parsed.ready && parsed.controlPort && parsed.mediaPort) {
                            settled = true;
                            clearTimeout(timer);
                            resolve({
                                controlPort: Number(parsed.controlPort),
                                mediaPort: Number(parsed.mediaPort),
                                token,
                                discordPid: process.pid,
                                version: String(parsed.version || "0.1.0")
                            });
                        }
                    } catch {}
                }
            });

            child.once("error", err => {
                writeLogLine("DAEMON", `Spawn error: ${err.message}`);
                if (!settled) {
                    settled = true;
                    clearTimeout(timer);
                    reject(err);
                }
            });

            child.once("exit", code => {
                writeLogLine("DAEMON", `Exited with code=${code}`);
                daemonHandle = null;
                resetNativeCaches();
                if (!settled) {
                    settled = true;
                    clearTimeout(timer);
                    reject(new Error(`screenshare-daemon terminó inesperadamente (code=${code})`));
                }
            });
        });

        const cpus = os.cpus();
        const cpuModel = cpus?.[0]?.model || "unknown";
        const ramGb = (os.totalmem() / (1024 ** 3)).toFixed(1);
        writeLogLine("HW", `os=${process.platform}/${process.arch} rel=${os.release()} cpu="${cpuModel}" cores=${cpus.length} ram=${ramGb}GB`);

        daemonHandle = { child, info: readyInfo };
        void daemonFetch<any>(readyInfo, "GET", "/api/capabilities")
            .then(caps => {
                writeLogLine("HW", `caps=${JSON.stringify({
                    os: caps?.os,
                    osBuild: caps?.osBuild,
                    displays: caps?.displays,
                    captureChain: caps?.captureChain,
                    encoderChain: caps?.encoderChain,
                    cloudflaredInstalled: caps?.cloudflaredInstalled,
                    gpu: caps?.gpu || caps?.gpuCapabilities || null
                })}`);
            })
            .catch(() => {});
        return readyInfo;
    })();

    try {
        return await daemonStartPromise;
    } finally {
        daemonStartPromise = null;
    }
}

async function daemonFetch<T>(
    info: DaemonSessionInfo,
    method: "GET" | "POST",
    route: string,
    body?: unknown
): Promise<T> {
    const res = await fetch(`http://127.0.0.1:${info.controlPort}${route}`, {
        method,
        headers: {
            "X-ScreenShare-Token": info.token,
            ...(body !== undefined ? { "Content-Type": "application/json" } : {})
        },
        body: body !== undefined ? JSON.stringify(body) : undefined
    });
    if (!res.ok) {
        const text = await res.text().catch(() => "");
        throw new Error(`Daemon ${route} HTTP ${res.status}: ${text}`);
    }
    return (await res.json()) as T;
}

function stopDaemonSync(): void {
    if (!daemonHandle) return;
    try {
        daemonHandle.child.stdin?.end();
        daemonHandle.child.kill();
    } catch {}
    daemonHandle = null;
    resetNativeCaches();
}

app.once("before-quit", () => {
    stopDaemonSync();
    cleanupAllClipSessions();
    if (pipWindow && !pipWindow.isDestroyed()) {
        try { pipWindow.destroy(); } catch {}
    }
    pipWindow = null;
});

function parseHwndFromElectronId(id: string): number {
    // Electron formats window IDs as "window:<hwnd>:0"
    const m = id.match(/^window:(\d+)/);
    return m ? Number(m[1]) : 0;
}

export async function startDaemon(_ev: IpcMainInvokeEvent): Promise<DaemonSessionInfo> {
    return ensureDaemon();
}

export async function stopDaemon(_ev: IpcMainInvokeEvent): Promise<{ ok: boolean }> {
    if (daemonHandle) {
        try {
            await daemonFetch(daemonHandle.info, "POST", "/api/room/close", { rotateTunnel: false });
        } catch {}
    }
    stopDaemonSync();
    return { ok: true };
}

async function getCapabilitiesCached(info: DaemonSessionInfo): Promise<SystemCapabilities> {
    if (cachedCapabilities && Date.now() - cachedCapabilities.at < CAPS_CACHE_TTL_MS) {
        return cachedCapabilities.data;
    }
    const caps = await daemonFetch<SystemCapabilities>(info, "GET", "/api/capabilities");
    cachedCapabilities = { data: caps, at: Date.now() };
    return caps;
}

export async function getCapabilities(_ev: IpcMainInvokeEvent): Promise<SystemCapabilities> {
    const info = await ensureDaemon();
    return getCapabilitiesCached(info);
}

function safeDataUrl(img: { isEmpty?: () => boolean; toDataURL?: () => string } | null | undefined): string | undefined {
    if (!img) return undefined;
    try {
        if (typeof img.isEmpty === "function" && img.isEmpty()) return undefined;
        const url = img.toDataURL?.();
        if (url && url.startsWith("data:image/") && url.length > 96) return url;
    } catch {}
    return undefined;
}

const JUNK_WINDOW_TITLE_RE = /^(|barra de men[uú]s|menu bar|program manager|taskbar|barra de tareas|windows input experience|microsoft text input application|default ime|msctfime ui|nvidia geforce overlay|main\.wnd|desktop|window|mesa|dock|ilha din[aâ]mica|isla din[aá]mica|dynamic island)$/i;
const SHELL_PROCESS_RE = /^(searchhost|shellexperiencehost|startmenuexperiencehost|textinputhost|lockapp|dwm|wacos|rainmeter|wallpaper32|wallpaper64|lively|translucenttb|seelenui|yasb)(\.exe)?$/i;

async function fetchCaptureSourcesFresh(): Promise<SourcesCachePayload> {
    if (sourcesInFlight) return sourcesInFlight;
    sourcesInFlight = (async () => {
        const info = await ensureDaemon();
        // macOS: nudge user if Screen Recording permission is not yet granted
        if (process.platform === "darwin" && typeof systemPreferences?.getMediaAccessStatus === "function") {
            try {
                const st = systemPreferences.getMediaAccessStatus("screen");
                if (st === "denied") {
                    console.warn("[ScreenShareEnhanced] Permiso de Grabación de Pantalla denegado en macOS.");
                }
            } catch {}
        }

        const isLinuxWayland = process.platform === "linux" && Boolean(
            process.env.WAYLAND_DISPLAY ||
            process.env.HYPRLAND_INSTANCE_SIGNATURE ||
            String(process.env.XDG_SESSION_TYPE || "").toLowerCase() === "wayland"
        );

        const [caps, nativeResp, electronSources] = await Promise.all([
            getCapabilitiesCached(info),
            daemonFetch<{ sources: NativeCaptureSource[] }>(info, "GET", "/api/sources").catch(() => ({ sources: [] })),
            desktopCapturer.getSources({
                types: ["screen", "window"],
                thumbnailSize: { width: 320, height: 180 },
                fetchWindowIcons: true
            }).catch(() => [])
        ]);

        const byHwnd = new Map<number, NativeCaptureSource>();
        const byTitle = new Map<string, NativeCaptureSource>();
        for (const s of nativeResp.sources) {
            if (s.hwnd) byHwnd.set(s.hwnd, s);
            if (s.title) byTitle.set(s.title.toLowerCase(), s);
        }

        const nativeWindows = nativeResp.sources.filter(s => s.kind === "window");
        const useStrictNativeFilter = process.platform === "win32" && nativeWindows.length > 0;

        const merged: NativeCaptureSource[] = [];
        const seenIds = new Set<string>();
        for (const eSrc of electronSources) {
            const isScreen = eSrc.id.startsWith("screen:");
            const rawTitle = String(eSrc.name || "").trim();
            if (!isScreen && JUNK_WINDOW_TITLE_RE.test(rawTitle)) continue;

            const hwnd = isScreen ? 0 : parseHwndFromElectronId(eSrc.id);
            const match = (!isScreen && hwnd && byHwnd.get(hwnd))
                || (!isScreen && byTitle.get(rawTitle.toLowerCase()))
                || null;

            // On Windows, strictly drop any window that isn't a real Alt+Tab application window!
            // This eliminates WacOS overlays ("Mesa", "Dock", "Ilha Dinâmica", "Barra de menus"), widgets, and shells.
            if (!isScreen && useStrictNativeFilter && !match) continue;
            if (match?.processName && SHELL_PROCESS_RE.test(match.processName)) continue;

            const resolvedTitle = String(match?.title || rawTitle || (isScreen ? "Pantalla" : "")).trim();
            if (!isScreen && (!resolvedTitle || JUNK_WINDOW_TITLE_RE.test(resolvedTitle))) continue;
            if (!isScreen && seenIds.has(eSrc.id)) continue;
            seenIds.add(eSrc.id);

            const thumb = safeDataUrl(eSrc.thumbnail as any);
            const icon = safeDataUrl(eSrc.appIcon as any);
            if (!isScreen && !thumb && !match) continue;

            merged.push({
                id: match?.id || eSrc.id,
                electronSourceId: eSrc.id,
                kind: isScreen ? "screen" : "window",
                title: resolvedTitle,
                pid: match?.pid || 0,
                width: match?.width || 0,
                height: match?.height || 0,
                x: match?.x || 0,
                y: match?.y || 0,
                isPrimary: match?.isPrimary || false,
                hwnd: match?.hwnd || hwnd,
                processName: match?.processName || null,
                refreshHz: match?.refreshHz || 0,
                thumbnailDataUrl: thumb,
                appIconDataUrl: icon
            });
        }

        // Also copy detected refreshHz, real HMONITOR handle (hwnd), and native resolution onto Electron screen entries cleanly
        const nativeScreens = nativeResp.sources.filter(s => s.kind === "screen");
        let screenIdx = 0;
        for (const item of merged) {
            if (item.kind === "screen") {
                const ns = nativeScreens[screenIdx++];
                if (ns) {
                    if (ns.refreshHz) item.refreshHz = ns.refreshHz;
                    const parsedHmon = Number(String(ns.id || "").match(/^screen:(\d+)/)?.[1] || 0);
                    if (ns.hwnd) item.hwnd = ns.hwnd;
                    else if (parsedHmon > 0 && process.platform === "win32") item.hwnd = parsedHmon;
                    if (ns.width) item.width = ns.width;
                    if (ns.height) item.height = ns.height;
                    if (ns.isPrimary) item.isPrimary = true;
                }
            }
        }

        // On Linux Wayland / Hyprland, if Chromium desktopCapturer returned 0 screens, expose the native
        // xdg-desktop-portal chooser entry (invokes getDisplayMedia) + any real Hyprland clients for metadata!
        if (isLinuxWayland && !merged.some(s => s.kind === "screen")) {
            const isHypr = Boolean(process.env.HYPRLAND_INSTANCE_SIGNATURE);
            const maxHz = nativeScreens.reduce((m, s) => Math.max(m, s.refreshHz || 0), 60);
            merged.unshift({
                id: "wayland-portal",
                electronSourceId: "wayland-portal",
                kind: "screen",
                title: isHypr ? "Compartir vía Portal Hyprland (Wayland)" : "Compartir vía Portal Wayland (PipeWire)",
                pid: 0,
                width: nativeScreens[0]?.width || 1920,
                height: nativeScreens[0]?.height || 1080,
                x: 0,
                y: 0,
                isPrimary: true,
                hwnd: 0,
                processName: isHypr ? "hyprland" : "wayland",
                refreshHz: maxHz
            });
        }

        // Screens first, then windows (prioritize ones with real thumbnails and native PID)
        merged.sort((a, b) => {
            if (a.kind !== b.kind) return a.kind === "screen" ? -1 : 1;
            if (a.isPrimary !== b.isPrimary) return a.isPrimary ? -1 : 1;
            if (a.kind === "window") {
                const aScore = (a.thumbnailDataUrl ? 2 : 0) + (a.pid ? 1 : 0);
                const bScore = (b.thumbnailDataUrl ? 2 : 0) + (b.pid ? 1 : 0);
                if (aScore !== bScore) return bScore - aScore;
            }
            return a.title.localeCompare(b.title);
        });

        const payload: SourcesCachePayload = {
            sources: merged,
            discordPid: process.pid,
            processLoopbackSupported: caps.processLoopbackSupported,
            cached: false
        };
        cachedSources = { data: payload, at: Date.now() };
        return payload;
    })();
    try {
        return await sourcesInFlight;
    } finally {
        sourcesInFlight = null;
    }
}

export async function listCaptureSources(
    _ev: IpcMainInvokeEvent,
    opts?: { forceRefresh?: boolean }
): Promise<SourcesCachePayload> {
    if (!opts?.forceRefresh && cachedSources) {
        if (Date.now() - cachedSources.at > SOURCES_FRESH_TTL_MS) {
            void fetchCaptureSourcesFresh().catch(() => {});
        }
        return { ...cachedSources.data, cached: true };
    }
    return fetchCaptureSourcesFresh();
}

export async function createRoom(
    _ev: IpcMainInvokeEvent,
    payload: {
        hostName?: string;
        profile?: string;
        sourceTitle?: string;
        preferTunnel?: boolean;
        streamBitrateBps?: number;
        maxWidth?: number;
        maxHeight?: number;
        maxFps?: number;
        uploadBudgetMbps?: number;
        maxDirectViewers?: number;
        maxRelayViewers?: number;
        customWatchBaseUrl?: string;
        turnUrl?: string;
        turnUsername?: string;
        turnCredential?: string;
        turnRestSecret?: string;
        forceTurnRelay?: boolean;
    }
): Promise<{ room: RoomInfo; daemon: DaemonSessionInfo }> {
    const daemon = await ensureDaemon();
    const room = await daemonFetch<RoomInfo>(daemon, "POST", "/api/room/create", payload);
    return { room, daemon };
}

export async function closeRoom(
    _ev: IpcMainInvokeEvent,
    opts?: { rotateTunnel?: boolean }
): Promise<{ ok: boolean }> {
    if (!daemonHandle) return { ok: true };
    try {
        await daemonFetch(daemonHandle.info, "POST", "/api/room/close", {
            rotateTunnel: opts?.rotateTunnel ?? false
        });
    } catch {}
    return { ok: true };
}

export interface TunnelStatusPayload {
    running: boolean;
    starting: boolean;
    binaryInstalled?: boolean;
    publicUrl?: string | null;
    wsUrl?: string | null;
    error?: string | null;
}

export async function getRoomStatus(_ev: IpcMainInvokeEvent): Promise<{ room: RoomInfo | null; tunnel?: TunnelStatusPayload }> {
    if (!daemonHandle) return { room: null };
    try {
        return await daemonFetch<{ room: RoomInfo | null; tunnel?: TunnelStatusPayload }>(daemonHandle.info, "GET", "/api/room/status");
    } catch {
        return { room: null };
    }
}

export async function prewarmTunnel(_ev: IpcMainInvokeEvent): Promise<{ ok: boolean; tunnel?: TunnelStatusPayload }> {
    try {
        const info = await ensureDaemon();
        const tunnel = await daemonFetch<TunnelStatusPayload>(info, "POST", "/api/tunnel/prewarm");
        return { ok: true, tunnel };
    } catch {
        return { ok: false };
    }
}

export async function uploadRoomPreview(
    _ev: IpcMainInvokeEvent,
    dataUrl: string
): Promise<{ ok: boolean }> {
    if (!daemonHandle || !dataUrl || !dataUrl.startsWith("data:image/")) {
        return { ok: false };
    }
    const comma = dataUrl.indexOf(",");
    if (comma < 0) return { ok: false };
    const buf = Buffer.from(dataUrl.slice(comma + 1), "base64");
    if (buf.length === 0 || buf.length > 2 * 1024 * 1024) return { ok: false };
    try {
        const res = await fetch(`http://127.0.0.1:${daemonHandle.info.controlPort}/api/room/preview`, {
            method: "POST",
            headers: {
                "X-ScreenShare-Token": daemonHandle.info.token,
                "Content-Type": "image/jpeg"
            },
            body: buf
        });
        return { ok: res.ok };
    } catch {
        return { ok: false };
    }
}

export async function startAudioLoopback(
    _ev: IpcMainInvokeEvent,
    target: AudioTarget
): Promise<AudioStatus> {
    const info = await ensureDaemon();
    return daemonFetch<AudioStatus>(info, "POST", "/api/audio/start", { target });
}

export async function stopAudioLoopback(_ev: IpcMainInvokeEvent): Promise<AudioStatus | null> {
    if (!daemonHandle) return null;
    try {
        return await daemonFetch<AudioStatus>(daemonHandle.info, "POST", "/api/audio/stop");
    } catch {
        return null;
    }
}

export async function startNativeStream(
    _ev: IpcMainInvokeEvent,
    payload: { kind: "screen" | "window"; hwnd: number; width: number; height: number; fps: number; bitrateBps: number }
): Promise<{ ok: boolean; stats?: any; error?: string }> {
    const info = await ensureDaemon();
    return daemonFetch(info, "POST", "/api/stream/start", payload);
}

export async function stopNativeStream(_ev: IpcMainInvokeEvent): Promise<{ ok: boolean }> {
    if (!daemonHandle) return { ok: true };
    try {
        return await daemonFetch(daemonHandle.info, "POST", "/api/stream/stop");
    } catch {
        return { ok: true };
    }
}

export async function getNativeStreamStats(_ev: IpcMainInvokeEvent): Promise<any> {
    if (!daemonHandle) return { running: false, viewers: 0 };
    try {
        return await daemonFetch(daemonHandle.info, "GET", "/api/stream/stats");
    } catch {
        return { running: false, viewers: 0 };
    }
}

export async function updateNativeStreamConfig(
    _ev: IpcMainInvokeEvent,
    payload: { width?: number; height?: number; fps?: number; bitrateBps?: number }
): Promise<{ ok: boolean }> {
    if (!daemonHandle) return { ok: false };
    try {
        return await daemonFetch(daemonHandle.info, "POST", "/api/stream/config", payload);
    } catch {
        return { ok: false };
    }
}

export async function openExternalUrl(_ev: IpcMainInvokeEvent, url: string): Promise<{ ok: boolean }> {
    if (/^https?:\/\//i.test(url)) {
        await shell.openExternal(url);
        return { ok: true };
    }
    return { ok: false };
}

export async function startIrohWatch(
    _ev: IpcMainInvokeEvent,
    watchUrl: string,
    viewerName?: string
): Promise<{
    ok: boolean;
    sessionId?: string;
    wsUrl?: string;
    mode?: string;
    rttMs?: number | null;
    error?: string;
}> {
    try {
        const info = await ensureDaemon();
        const res = await fetch(`http://127.0.0.1:${info.controlPort}/api/iroh/watch/start`, {
            method: "POST",
            headers: {
                "X-ScreenShare-Token": info.token,
                "Content-Type": "application/json"
            },
            body: JSON.stringify({ watchUrl, viewerName: viewerName || "Espectador" })
        });
        const json: any = await res.json().catch(() => null);
        if (!res.ok || !json?.ok || !json?.wsPath) {
            return { ok: false, error: json?.error || `HTTP ${res.status}` };
        }
        return {
            ok: true,
            sessionId: String(json.sessionId),
            wsUrl: `ws://127.0.0.1:${info.controlPort}${json.wsPath}`,
            mode: String(json.mode || "iroh-direct"),
            rttMs: json.rttMs ?? null
        };
    } catch (err: any) {
        return { ok: false, error: err?.message || "iroh watch error" };
    }
}

export async function stopIrohWatch(_ev: IpcMainInvokeEvent, sessionId: string): Promise<{ ok: boolean }> {
    if (!daemonHandle || !sessionId) return { ok: true };
    try {
        await daemonFetch(daemonHandle.info, "POST", "/api/iroh/watch/stop", { sessionId });
    } catch {}
    return { ok: true };
}

const FIREWALL_RULE_NAME = "ScreenShare Enhanced P2P";

async function checkWindowsFirewallAllowed(binPath: string): Promise<boolean> {
    try {
        const { stdout } = await execFileAsync(
            "powershell.exe",
            [
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                `$p = '${binPath.replace(/'/g, "''")}'; $ok = Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | Where-Object { $_.Program -and $_.Program.ToLower() -eq $p.ToLower() } | Get-NetFirewallRule -ErrorAction SilentlyContinue | Where-Object { $_.Enabled -eq 'True' -and $_.Direction -eq 'Inbound' -and $_.Action -eq 'Allow' }; if ($ok) { 'ALLOWED' } else { 'MISSING' }`
            ],
            { windowsHide: true, timeout: 6000 }
        );
        return stdout.includes("ALLOWED");
    } catch {
        return false;
    }
}

export async function checkFirewallStatus(_ev: IpcMainInvokeEvent): Promise<{
    supported: boolean;
    allowed: boolean;
    platform: string;
    binaryPath: string | null;
}> {
    if (process.platform !== "win32") {
        return { supported: false, allowed: true, platform: process.platform, binaryPath: null };
    }
    const bin = resolveDaemonBinary();
    if (!bin) {
        return { supported: true, allowed: false, platform: "win32", binaryPath: null };
    }
    if (cachedFirewallStatus && cachedFirewallStatus.bin === bin && Date.now() - cachedFirewallStatus.at < FIREWALL_CACHE_TTL_MS) {
        return { supported: true, allowed: cachedFirewallStatus.allowed, platform: "win32", binaryPath: bin };
    }
    const allowed = await checkWindowsFirewallAllowed(bin);
    cachedFirewallStatus = { allowed, at: Date.now(), bin };
    return { supported: true, allowed, platform: "win32", binaryPath: bin };
}

/**
 * Triggers a standard Windows UAC elevation prompt to add explicit Inbound Allow rules
 * (UDP + TCP) for screenshare-daemon.exe in Windows Defender Firewall so direct P2P works cleanly.
 */
export async function allowInFirewall(_ev: IpcMainInvokeEvent): Promise<{
    ok: boolean;
    allowed: boolean;
    message: string;
}> {
    if (process.platform !== "win32") {
        return {
            ok: true,
            allowed: true,
            message: "En macOS/Linux no hace falta configurar Firewall de Windows."
        };
    }
    const bin = resolveDaemonBinary();
    if (!bin) {
        return { ok: false, allowed: false, message: "No se encontró screenshare-daemon.exe." };
    }

    const escapedBin = bin.replace(/'/g, "''");
    const ruleName = FIREWALL_RULE_NAME;
    // Remove any stale rules with our name or blocking rules for this exact binary, then add clean Allow UDP+TCP rules.
    const innerCmd = [
        `netsh advfirewall firewall delete rule name="${ruleName} (UDP)" program="${bin}" 2>$null | Out-Null`,
        `netsh advfirewall firewall delete rule name="${ruleName} (TCP)" program="${bin}" 2>$null | Out-Null`,
        `Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | Where-Object { $_.Program -and $_.Program.ToLower() -eq '${escapedBin.toLowerCase()}' } | Get-NetFirewallRule -ErrorAction SilentlyContinue | Where-Object { $_.Action -eq 'Block' -and $_.Direction -eq 'Inbound' } | Remove-NetFirewallRule -ErrorAction SilentlyContinue`,
        `netsh advfirewall firewall add rule name="${ruleName} (UDP)" dir=in action=allow program="${bin}" protocol=UDP enable=yes profile=any`,
        `netsh advfirewall firewall add rule name="${ruleName} (TCP)" dir=in action=allow program="${bin}" protocol=TCP enable=yes profile=any`
    ].join("; ");

    // Use UTF-16LE Base64 -EncodedCommand so paths with spaces/quotes never break Start-Process quoting.
    const encodedCmd = Buffer.from(innerCmd, "utf16le").toString("base64");

    try {
        await execFileAsync(
            "powershell.exe",
            [
                "-NoProfile",
                "-Command",
                `Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','${encodedCmd}'`
            ],
            { windowsHide: true, timeout: 60_000 }
        );
    } catch {
        return {
            ok: false,
            allowed: false,
            message: "Se canceló la solicitud de permisos de administrador (UAC) o agotó el tiempo de espera."
        };
    }

    const allowed = await checkWindowsFirewallAllowed(bin);
    cachedFirewallStatus = { allowed, at: Date.now(), bin };
    return {
        ok: allowed,
        allowed,
        message: allowed
            ? "Permisos de Firewall activados para P2P directo."
            : "No se pudo confirmar la regla de Firewall. Inténtalo de nuevo."
    };
}

export async function clipSessionInit(
    _ev: IpcMainInvokeEvent,
    sessionId: string
): Promise<{ ok: boolean; spoolDir: string; diskFreeBytes: number }> {
    return initClipSession(sessionId);
}

export async function clipSpillChunk(
    _ev: IpcMainInvokeEvent,
    sessionId: string,
    chunkId: number,
    data: Uint8Array | ArrayBuffer
): Promise<ClipSpillResult> {
    return spillClipChunk(sessionId, chunkId, data);
}

export async function clipDeleteChunk(
    _ev: IpcMainInvokeEvent,
    sessionId: string,
    chunkId: number
): Promise<{ ok: boolean }> {
    return deleteClipChunk(sessionId, chunkId);
}

export async function clipSaveAssembled(
    _ev: IpcMainInvokeEvent,
    payload: ClipSavePayload
): Promise<ClipSaveResult> {
    let videosDir: string | undefined;
    try {
        videosDir = app.getPath("videos");
    } catch {
        try { videosDir = app.getPath("downloads"); } catch {}
    }
    const res = await saveAssembledClip(payload, videosDir);
    if (res.ok && res.path) {
        writeLogLine("CLIP", `Saved clip path="${res.path}" size=${res.sizeBytes || 0}B format=${payload.format || "webm-clusters"}`);
    } else {
        writeLogLine("CLIP", `Save failed err=${res.error || "unknown"}`);
    }
    return res;
}

export async function clipSessionCleanup(
    _ev: IpcMainInvokeEvent,
    sessionId: string
): Promise<{ ok: boolean }> {
    return cleanupClipSession(sessionId);
}

export async function clipOpenFolder(_ev: IpcMainInvokeEvent): Promise<{ ok: boolean }> {
    try {
        let videosDir: string | undefined;
        try { videosDir = app.getPath("videos"); } catch {}
        const dir = getClipOutputDir(videosDir);
        await shell.openPath(dir);
        return { ok: true };
    } catch {
        return { ok: false };
    }
}

export async function openPopoutPip(_ev: IpcMainInvokeEvent, url: string): Promise<{ ok: boolean }> {
    if (!/^https?:\/\//i.test(url)) return { ok: false };
    if (pipWindow && !pipWindow.isDestroyed()) {
        await pipWindow.loadURL(url);
        pipWindow.show();
        pipWindow.focus();
        return { ok: true };
    }
    pipWindow = new BrowserWindow({
        width: 640,
        height: 360,
        alwaysOnTop: true,
        autoHideMenuBar: true,
        backgroundColor: "#090b10",
        title: "ScreenShare Enhanced — P2P"
    });
    pipWindow.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
    pipWindow.on("closed", () => { pipWindow = null; });
    await pipWindow.loadURL(url);
    return { ok: true };
}
