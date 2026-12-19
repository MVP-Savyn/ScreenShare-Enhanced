/*
 * ScreenShare Enhanced Non-Destructive Add-on Chain-Loader (GPL-3.0)
 * Works standalone OR alongside CinemaCord on top of Vencord / Equicord without modifying client files.
 * Registers ScreenShareEnhanced as an opt-in (default OFF) plugin: zero sidecar overhead until enabled.
 */
"use strict";

const electron = require("electron");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const { app, ipcMain, session } = electron;
const ADDON_DIR = __dirname;
const HOME_DIR = os.homedir();

function getDataBaseDir() {
    if (process.platform === "win32") return process.env.LOCALAPPDATA || path.join(HOME_DIR, "AppData", "Local");
    if (process.platform === "darwin") return path.join(HOME_DIR, "Library", "Application Support");
    return process.env.XDG_DATA_HOME || path.join(HOME_DIR, ".local", "share");
}

function getConfigBaseDir() {
    if (process.platform === "win32") return process.env.APPDATA || path.join(HOME_DIR, "AppData", "Roaming");
    if (process.platform === "darwin") return path.join(HOME_DIR, "Library", "Application Support");
    return process.env.XDG_CONFIG_HOME || path.join(HOME_DIR, ".config");
}

const DATA_BASE = getDataBaseDir();
const CONFIG_BASE = getConfigBaseDir();
const TARGET_CONFIG_PATH = path.join(DATA_BASE, "ScreenShareEnhanced", "addon-target.json");

function makeSyncCaptureEvent(realEvent) {
    const capture = Object.create(realEvent);
    let capturedValue;
    Object.defineProperty(capture, "returnValue", {
        configurable: true,
        enumerable: true,
        get() { return capturedValue; },
        set(val) { capturedValue = val; }
    });
    return { capture, getValue: () => capturedValue };
}

function resolveOriginalPatcher() {
    const candidates = [];
    try {
        if (fs.existsSync(TARGET_CONFIG_PATH)) {
            const cfg = JSON.parse(fs.readFileSync(TARGET_CONFIG_PATH, "utf8").replace(/^\uFEFF/, ""));
            if (cfg && typeof cfg.targetPatcher === "string" && cfg.targetPatcher.trim()) {
                candidates.push(cfg.targetPatcher.trim());
            }
        }
    } catch {}

    candidates.push(
        path.join(CONFIG_BASE, "Equicord", "equicord.asar"),
        path.join(CONFIG_BASE, "Equicord", "desktop.asar"),
        path.join(CONFIG_BASE, "Equicord", "dist", "desktop", "patcher.js"),
        path.join(CONFIG_BASE, "Equicord", "dist", "patcher.js"),
        path.join(CONFIG_BASE, "Vencord", "dist", "patcher.js"),
        path.join(CONFIG_BASE, "Vencord", "dist", "desktop", "patcher.js"),
        path.join(CONFIG_BASE, "Vencord", "vencord.asar"),
        path.join(CONFIG_BASE, "Vencord", "desktop.asar")
    );

    const selfPath = path.resolve(__filename).toLowerCase();
    for (const c of candidates) {
        try {
            if (!c) continue;
            const resolved = path.resolve(c);
            if (resolved.toLowerCase() === selfPath) continue;
            if (fs.existsSync(resolved)) return resolved;
        } catch {}
    }
    return null;
}

function setupScreenShareHooks() {
    let nativeMethods = {};
    try {
        nativeMethods = require(path.join(ADDON_DIR, "addon-native.cjs")) || {};
    } catch (err) {
        console.error("[ScreenShareEnhanced] Error loading addon-native.cjs:", err);
        return;
    }

    const sseMappings = {};
    for (const [methodName, fn] of Object.entries(nativeMethods)) {
        if (typeof fn !== "function") continue;
        const channel = `VencordPluginNative_ScreenShareEnhanced_${methodName}`;
        try { ipcMain.removeHandler(channel); } catch {}
        ipcMain.handle(channel, fn);
        sseMappings[methodName] = channel;
    }

    const wrapSyncListener = (channel, listener) => {
        if (channel === "VencordGetPluginIpcMethodMap") {
            return (event, ...args) => {
                const { capture, getValue } = makeSyncCaptureEvent(event);
                try { listener(capture, ...args); } catch {}
                const origVal = getValue();
                const base = (origVal && typeof origVal === "object") ? origVal : {};
                event.returnValue = base.ScreenShareEnhanced ? base : { ...base, ScreenShareEnhanced: sseMappings };
            };
        }
        if (channel === "VencordPreloadGetRendererJs") {
            return (event, ...args) => {
                const { capture, getValue } = makeSyncCaptureEvent(event);
                try { listener(capture, ...args); } catch {}
                let js = typeof getValue() === "string" ? getValue() : "";
                if (!js || js.includes("[ScreenShareEnhanced Add-on]")) {
                    event.returnValue = js;
                    return;
                }
                try {
                    const metaRe = /(\[[A-Za-z0-9_$]+\.name\]:\{folderName:"(?:src\/plugins\/)?_core\/settings\.tsx",userPlugin:!1\})/;
                    if (metaRe.test(js) && !js.includes("ScreenShareEnhanced:{folderName:")) {
                        js = js.replace(
                            metaRe,
                            'ScreenShareEnhanced:{folderName:"src/userplugins/screenShareEnhanced",userPlugin:!0},$1'
                        );
                    }
                    const addonJs = fs.readFileSync(path.join(ADDON_DIR, "addon-renderer.js"), "utf8");
                    event.returnValue = js + "\n;\n" + addonJs;
                } catch {
                    event.returnValue = js;
                }
            };
        }
        return listener;
    };

    const origOn = ipcMain.on.bind(ipcMain);
    const origAddListener = typeof ipcMain.addListener === "function" ? ipcMain.addListener.bind(ipcMain) : origOn;
    ipcMain.on = (ch, fn) => origOn(ch, wrapSyncListener(ch, fn));
    ipcMain.addListener = (ch, fn) => origAddListener(ch, wrapSyncListener(ch, fn));

    const origHandle = ipcMain.handle.bind(ipcMain);
    ipcMain.handle = function (channel, listener) {
        if (channel === "VencordGetRendererCss") {
            return origHandle(channel, async (event, ...args) => {
                const css = await listener(event, ...args);
                try {
                    const cssPath = path.join(ADDON_DIR, "addon-renderer.css");
                    if (fs.existsSync(cssPath)) {
                        return (typeof css === "string" ? css : "") + "\n" + fs.readFileSync(cssPath, "utf8");
                    }
                } catch {}
                return css;
            });
        }
        return origHandle(channel, listener);
    };

    app.whenReady().then(() => {
        const policies = globalThis.__SCREENSHARE_CSP_POLICIES__ || {};
        if (Object.keys(policies).length > 0) {
            const wr = session.defaultSession.webRequest;
            const origOnHeaders = wr.onHeadersReceived.bind(wr);
            const appendCsp = (headers) => {
                if (!headers) return headers;
                const key = Object.keys(headers).find(k => k.toLowerCase() === "content-security-policy");
                if (!key || !Array.isArray(headers[key]) || !headers[key][0]) return headers;
                let policy = String(headers[key][0]);
                for (const [host, directives] of Object.entries(policies)) {
                    for (const dir of directives) {
                        const re = new RegExp(`(${dir}\\b[^;]*)`, "i");
                        if (re.test(policy)) {
                            policy = policy.replace(re, match => (match.includes(host) ? match : `${match} ${host}`));
                        }
                    }
                }
                headers[key] = [policy];
                return headers;
            };
            wr.onHeadersReceived = function (filterOrListener, maybeListener) {
                const hasFilter = typeof filterOrListener !== "function";
                const userListener = hasFilter ? maybeListener : filterOrListener;
                if (typeof userListener !== "function") return origOnHeaders(filterOrListener, maybeListener);
                const wrapped = (details, cb) => {
                    userListener(details, res => {
                        try { if (res?.responseHeaders) res.responseHeaders = appendCsp(res.responseHeaders); } catch {}
                        cb(res);
                    });
                };
                return hasFilter ? origOnHeaders(filterOrListener, wrapped) : origOnHeaders(wrapped);
            };
        }
    }).catch(() => {});
}

// Export reusable hook for CinemaCord's chain-loader to mount this module opt-in
module.exports = { setupScreenShareHooks };

if (require.main === module) {
    const targetPatcher = resolveOriginalPatcher();
    setupScreenShareHooks();
    if (targetPatcher) {
        require(targetPatcher);
    }
}
