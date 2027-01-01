import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const outDir = path.join(rootDir, "release-out", "addon-dist");

const require = createRequire(import.meta.url);
const esbuild = require("esbuild");

function normalizeTargetPlatform(raw) {
    const val = String(raw || "").trim().toLowerCase();
    if (!val) return null;
    return val
        .replace(/^win32(?=-|$)/, "win")
        .replace(/^windows(?=-|$)/, "win")
        .replace(/^darwin(?=-|$)/, "macos")
        .replace(/^mac(?=-|$)/, "macos")
        .replace(/x86_64$/, "x64")
        .replace(/amd64$/, "x64")
        .replace(/aarch64$/, "arm64");
}

function detectTargetPlatform() {
    const fromEnv = normalizeTargetPlatform(process.env.TARGET_PLATFORM || process.env.PLUGIN_PLATFORM);
    if (fromEnv) return fromEnv;
    if (process.platform === "win32") return process.arch === "arm64" ? "win-arm64" : "win-x64";
    if (process.platform === "darwin") return "macos-universal";
    return process.arch === "arm64" ? "linux-arm64" : "linux-x64";
}

function resolveVersion(pkgVersion, manifestVersion) {
    const refTag =
        process.env.GITHUB_REF_TYPE === "tag"
            ? process.env.GITHUB_REF_NAME
            : process.env.GITHUB_REF?.startsWith("refs/tags/")
              ? process.env.GITHUB_REF.slice("refs/tags/".length)
              : "";
    const raw =
        process.env.PLUGIN_VERSION ||
        process.env.RELEASE_TAG ||
        refTag ||
        pkgVersion ||
        manifestVersion ||
        "";
    const cleaned = String(raw).trim().replace(/^v/i, "");
    if (!/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(cleaned)) {
        throw new Error(`Invalid plugin version "${raw}" (normalized: "${cleaned}")`);
    }
    return cleaned;
}

fs.mkdirSync(outDir, { recursive: true });

// 1. Build addon-native.cjs (Electron Main Process)
const cspShimPlugin = {
    name: "screenshare-csp-shim",
    setup(build) {
        build.onResolve({ filter: /^@main\/csp$/ }, () => ({
            path: "@main/csp",
            namespace: "sse-csp"
        }));
        build.onLoad({ filter: /.*/, namespace: "sse-csp" }, () => ({
            contents: `
export const ConnectSrc = ["connect-src"];
export const ImageAndMediaSrc = ["img-src", "media-src", "connect-src"];
export const FrameSrc = ["frame-src", "child-src"];
export const CspPolicies = globalThis.__SCREENSHARE_CSP_POLICIES__ || (globalThis.__SCREENSHARE_CSP_POLICIES__ = {});
`,
            loader: "js"
        }));
    }
};

await esbuild.build({
    entryPoints: [path.join(rootDir, "plugin", "native.ts")],
    bundle: true,
    platform: "node",
    format: "cjs",
    target: "node20",
    outfile: path.join(outDir, "addon-native.cjs"),
    external: ["electron", "original-fs"],
    plugins: [cspShimPlugin],
    minify: true,
    logLevel: "info"
});

// 2. Build addon-renderer.js + addon-renderer.css (Renderer Process)
const lazyHelperCode = `
function __lazy(getter) {
    return new Proxy(function () {}, {
        get(_, prop) {
            const t = getter();
            if (t == null) return undefined;
            const v = t[prop];
            return typeof v === "function" ? v.bind(t) : v;
        },
        apply(_, thisArg, args) { return getter().apply(thisArg, args); }
    });
}
function __fn(getter) { return function (...args) { return getter().apply(this, args); }; }
`;

const vencordGlobalsPlugin = {
    name: "screenshare-vencord-globals",
    setup(build) {
        const virtualModules = {
            "@webpack/common": `${lazyHelperCode}
export const React = __lazy(() => window.Vencord.Webpack.Common.React);
export const ReactDOM = __lazy(() => window.Vencord.Webpack.Common.ReactDOM);
export const UserStore = __lazy(() => window.Vencord.Webpack.Common.UserStore);
export const openModal = __fn(() => window.Vencord.Webpack.Common.openModal);
export const showToast = __fn(() => window.Vencord.Webpack.Common.showToast);
export const useEffect = __fn(() => window.Vencord.Webpack.Common.useEffect);
export const useMemo = __fn(() => window.Vencord.Webpack.Common.useMemo);
export const useRef = __fn(() => window.Vencord.Webpack.Common.useRef);
export const useState = __fn(() => window.Vencord.Webpack.Common.useState);
`,
            "@api/ChatButtons": `export const ChatBarButton = (props) => window.Vencord.Webpack.Common.React.createElement(window.Vencord.Api.ChatButtons.ChatBarButton, props);`,
            "@api/Settings": `${lazyHelperCode}
export const definePluginSettings = __fn(() => window.Vencord.Api.Settings.definePluginSettings);
`,
            "@utils/discord": `${lazyHelperCode}
export const copyWithToast = __fn(() => window.Vencord.Util.copyWithToast);
export const getCurrentChannel = __fn(() => window.Vencord.Util.getCurrentChannel);
export const sendMessage = __fn(() => window.Vencord.Util.sendMessage);
`,
            "@utils/types": `
export default function definePlugin(p) { return p; }
export const OptionType = { STRING: 0, NUMBER: 1, BIGINT: 2, BOOLEAN: 3, SELECT: 4, SLIDER: 5, COMPONENT: 6, CUSTOM: 7 };
`
        };

        build.onResolve({ filter: /^@(webpack|api|utils)\// }, args => {
            if (args.path in virtualModules) return { path: args.path, namespace: "sse-vc-global" };
            return null;
        });
        build.onLoad({ filter: /.*/, namespace: "sse-vc-global" }, args => ({
            contents: virtualModules[args.path],
            loader: "js"
        }));
    }
};

const entryCode = `
import pluginDef from "../plugin/index.tsx";
(function () {
    try {
        const VC = window.Vencord;
        if (!VC?.Plugins?.plugins || VC.Plugins.plugins.ScreenShareEnhanced) return;
        const p = pluginDef;
        VC.Plugins.plugins[p.name] = p;
        const Settings = VC.Settings || VC.Api?.Settings?.Settings;
        // Opt-in by default: user activates the toggle in Vencord/Equicord Plugins to enable this module!
        if (Settings?.plugins && !Settings.plugins[p.name]) {
            Settings.plugins[p.name] = { enabled: false };
        }
        if (p.settings) p.settings.pluginName = p.name;
        console.log("[ScreenShareEnhanced Add-on] Registrado (opt-in) en Vencord/Equicord.");
    } catch (err) {
        console.error("[ScreenShareEnhanced Add-on] Error registrando plugin:", err);
    }
})();
`;

const rendererCssOut = path.join(outDir, "addon-renderer.css");
try { fs.unlinkSync(rendererCssOut); } catch {}

const tmpEntry = path.join(rootDir, "addon", ".addon-entry.tmp.ts");
fs.writeFileSync(tmpEntry, entryCode, "utf8");
try {
    await esbuild.build({
        entryPoints: [tmpEntry],
        bundle: true,
        platform: "browser",
        format: "iife",
        target: "es2022",
        jsx: "transform",
        jsxFactory: "window.Vencord.Webpack.Common.React.createElement",
        jsxFragment: "window.Vencord.Webpack.Common.React.Fragment",
        outfile: path.join(outDir, "addon-renderer.js"),
        plugins: [vencordGlobalsPlugin],
        minify: true,
        logLevel: "info"
    });
} finally {
    try { fs.unlinkSync(tmpEntry); } catch {}
}

// Ensure addon-renderer.css is present if plugin/styles.css exists and esbuild did not emit one
const sourceCss = path.join(rootDir, "plugin", "styles.css");
if (!fs.existsSync(rendererCssOut) && fs.existsSync(sourceCss)) {
    fs.copyFileSync(sourceCss, rendererCssOut);
}

fs.copyFileSync(path.join(__dirname, "chain-loader.js"), path.join(outDir, "chain-loader.js"));

// 3. Copy native sidecar binary matching target platform
const targetPlatform = detectTargetPlatform();
const isWindowsTarget = targetPlatform.startsWith("win-");
const daemonExe = isWindowsTarget ? "screenshare-daemon.exe" : "screenshare-daemon";
const daemonSrc = path.join(rootDir, "daemon", "target", "release", daemonExe);
const binDir = path.join(outDir, "bin");
if (fs.existsSync(daemonSrc)) {
    fs.mkdirSync(binDir, { recursive: true });
    const dest = path.join(binDir, daemonExe);
    fs.copyFileSync(daemonSrc, dest);
    if (!isWindowsTarget) {
        try { fs.chmodSync(dest, 0o755); } catch {}
    }
}

// 4. Generate manifest.json strictly compliant with PLUGIN_PACKAGING.md
const baseManifest = JSON.parse(fs.readFileSync(path.join(rootDir, "manifest.json"), "utf8"));
const pkg = JSON.parse(fs.readFileSync(path.join(rootDir, "package.json"), "utf8"));
const version = resolveVersion(pkg.version, baseManifest.version);

const rawIpcPrefix = String(baseManifest.ipcPrefix || baseManifest.id || "ScreenShareEnhanced")
    .replace(/^VencordPluginNative_/, "")
    .replace(/_+$/, "");

const fileIfExists = (relPath) => (fs.existsSync(path.join(outDir, relPath)) ? relPath : null);
const entrypoints = {
    native: fileIfExists("addon-native.cjs"),
    renderer: fileIfExists("addon-renderer.js"),
    css: fileIfExists("addon-renderer.css"),
    preload: fileIfExists("addon-preload.js")
};

const sidecarRelPath = `bin/${daemonExe}`;
const hasSidecar = fs.existsSync(path.join(outDir, sidecarRelPath));

let iconRelPath = null;
const configuredIcon = typeof baseManifest.icon === "string" ? baseManifest.icon.trim() : "";
if (configuredIcon && !path.isAbsolute(configuredIcon) && !configuredIcon.split(/[\\/]/).includes("..")) {
    const iconSrc = path.join(rootDir, configuredIcon);
    if (fs.existsSync(iconSrc)) {
        const iconSize = fs.statSync(iconSrc).size;
        if (iconSize > 64 * 1024) {
            throw new Error(`Plugin icon "${configuredIcon}" exceeds 64 KB limit (${iconSize} bytes)`);
        }
        const iconDest = path.join(outDir, configuredIcon);
        fs.mkdirSync(path.dirname(iconDest), { recursive: true });
        fs.copyFileSync(iconSrc, iconDest);
        iconRelPath = configuredIcon.replace(/\\/g, "/");
    }
}

const generatedManifest = {
    id: baseManifest.id || "ScreenShareEnhanced",
    name: baseManifest.name || "ScreenShare Enhanced",
    version,
    description: baseManifest.description || "",
    repo: baseManifest.repo || "MVP-Savyn/ScreenShare-Enhanced",
    ipcPrefix: rawIpcPrefix,
    folderName: baseManifest.folderName || "src/userplugins/screenshareenhanced",
    entrypoints,
    bin: hasSidecar ? "bin" : null,
    sidecarBinary: hasSidecar ? sidecarRelPath : null,
    icon: iconRelPath,
    platforms: [targetPlatform],
    csp: baseManifest.csp || {},
    allowFrameEmbedding: Array.isArray(baseManifest.allowFrameEmbedding) ? baseManifest.allowFrameEmbedding : [],
    i18n: baseManifest.i18n && typeof baseManifest.i18n === "object" && !Array.isArray(baseManifest.i18n)
        ? baseManifest.i18n
        : {}
};

fs.writeFileSync(
    path.join(outDir, "manifest.json"),
    JSON.stringify(generatedManifest, null, 2) + "\n",
    "utf8"
);

for (const f of fs.readdirSync(outDir)) {
    const full = path.join(outDir, f);
    const st = fs.statSync(full);
    if (st.isDirectory()) {
        for (const sub of fs.readdirSync(full)) {
            const subSz = fs.statSync(path.join(full, sub)).size;
            console.log(`SSE ADDON: ${f}/${sub} (${(subSz / 1024).toFixed(1)} KB)`);
        }
    } else {
        console.log(`SSE ADDON: ${f} (${(st.size / 1024).toFixed(1)} KB)`);
    }
}
