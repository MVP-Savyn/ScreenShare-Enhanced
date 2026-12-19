import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const outDir = path.join(rootDir, "release-out", "addon-dist");

const require = createRequire(import.meta.url);
const esbuild = require("esbuild");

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

fs.copyFileSync(path.join(__dirname, "chain-loader.js"), path.join(outDir, "chain-loader.js"));
fs.copyFileSync(path.join(rootDir, "manifest.json"), path.join(outDir, "manifest.json"));

const daemonExe = process.platform === "win32" ? "screenshare-daemon.exe" : "screenshare-daemon";
const daemonSrc = path.join(rootDir, "daemon", "target", "release", daemonExe);
if (fs.existsSync(daemonSrc)) {
    const binDir = path.join(outDir, "bin");
    fs.mkdirSync(binDir, { recursive: true });
    const dest = path.join(binDir, daemonExe);
    fs.copyFileSync(daemonSrc, dest);
    if (process.platform !== "win32") {
        try { fs.chmodSync(dest, 0o755); } catch {}
    }
}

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
