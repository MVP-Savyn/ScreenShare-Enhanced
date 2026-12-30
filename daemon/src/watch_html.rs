//! Zero-dependency standalone P2P WebRTC viewer page served directly by screenshare-daemon.
//! Minimalist hover-only SVG stats icon, zero button clutter, rich diagnostics report inside Stats HUD.

pub const WATCH_HTML: &str = r##"<!doctype html>
<html lang="es">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>ScreenShare Enhanced — P2P Directo</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body { background: #000; color: #f2f4f8; font-family: system-ui, -apple-system, Segoe UI, Roboto, sans-serif; height: 100vh; overflow: hidden; display: flex; align-items: center; justify-content: center; user-select: none; }
  .stage { position: relative; width: 100%; height: 100%; transform-origin: 0 0; touch-action: none; }
  .stage.zoomed { cursor: grab; will-change: transform; }
  .stage.panning { cursor: grabbing; will-change: transform; }
  video, canvas { width: 100%; height: 100%; object-fit: contain; background: #000; display: block; pointer-events: none; }
  canvas { display: none; }
  /* Hover-only minimalist translucent glass controls — zero clutter, zero emojis */
  .bar { position: fixed; top: 8px; left: 8px; right: 8px; display: flex; align-items: center; justify-content: space-between; pointer-events: none; gap: 8px; opacity: 0; transition: opacity 0.18s ease; z-index: 10; }
  body:hover .bar, body.show-status .bar, body.hud-open .bar, body.clip-menu-open .bar, body.zoomed .bar { opacity: 1; }
  .zoom-badge { pointer-events: auto; display: none; align-items: center; gap: 4px; height: 28px; padding: 0 9px; border-radius: 8px; background: rgba(10, 12, 18, .58); backdrop-filter: blur(18px) saturate(145%); -webkit-backdrop-filter: blur(18px) saturate(145%); border: 1px solid rgba(245,197,66,.42); color: #ffe08a; font-size: 11px; font-weight: 700; font-variant-numeric: tabular-nums; cursor: pointer; transition: background 0.15s ease, color 0.15s ease; box-shadow: 0 4px 14px rgba(0,0,0,.28); }
  body.zoomed .zoom-badge { display: inline-flex; }
  .zoom-badge:hover { background: rgba(245, 197, 66, .88); color: #161105; border-color: rgba(245,197,66,.95); }
  .bar-actions { display: flex; align-items: center; gap: 6px; pointer-events: none; flex-shrink: 0; }
  .pill { pointer-events: none; background: rgba(10, 12, 18, .54); backdrop-filter: blur(18px) saturate(145%); -webkit-backdrop-filter: blur(18px) saturate(145%); border: 1px solid rgba(255,255,255,.10); border-radius: 999px; padding: 4px 10px; font-size: 11px; font-weight: 600; display: flex; align-items: center; gap: 7px; color: rgba(242,244,248,.92); max-width: calc(100% - 76px); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; box-shadow: 0 4px 16px rgba(0,0,0,.28); }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: #f59e0b; flex-shrink: 0; }
  .dot.ok { background: #22c55e; }
  .dot.err { background: #ef4444; }
  .icon-btn { pointer-events: auto; position: relative; width: 28px; height: 28px; border-radius: 8px; background: rgba(10, 12, 18, .52); backdrop-filter: blur(18px) saturate(145%); -webkit-backdrop-filter: blur(18px) saturate(145%); border: 1px solid rgba(255,255,255,.12); color: rgba(242,244,248,.94); display: inline-flex; align-items: center; justify-content: center; cursor: pointer; transition: background 0.16s ease, color 0.16s ease, border-color 0.16s ease, transform 0.12s ease; flex-shrink: 0; box-shadow: 0 4px 14px rgba(0,0,0,.26); }
  .icon-btn:hover { background: rgba(245, 197, 66, .88); color: #161105; border-color: rgba(245,197,66,.95); }
  .icon-btn:active { transform: scale(0.95); }
  .icon-btn.clip-on::after { content: ""; position: absolute; top: 4px; right: 4px; width: 5px; height: 5px; border-radius: 50%; background: #f5c542; box-shadow: 0 0 6px rgba(245,197,66,.9); }
  .icon-btn.clip-saving { border-color: rgba(245,197,66,.75); color: #ffe08a; animation: sse-pulse 1s ease-in-out infinite; }
  .icon-btn.clip-flash { background: rgba(34, 197, 94, .82) !important; color: #052e16 !important; border-color: rgba(34,197,94,.95) !important; }
  @keyframes sse-pulse { 0%,100% { opacity: 1; } 50% { opacity: .52; } }
  body.hud-open #hudBtn { background: rgba(245, 197, 66, .20); color: #ffe08a; border-color: rgba(245,197,66,.52); }
  body.clip-menu-open #clipBtn { background: rgba(245, 197, 66, .18); color: #ffe08a; border-color: rgba(245,197,66,.48); }
  .clip-menu { position: fixed; top: 42px; right: 8px; min-width: 176px; max-height: calc(100vh - 54px); overflow: auto; background: rgba(10, 12, 18, .66); backdrop-filter: blur(22px) saturate(150%); -webkit-backdrop-filter: blur(22px) saturate(150%); border: 1px solid rgba(255,255,255,.12); border-radius: 11px; padding: 6px; display: none; flex-direction: column; gap: 2px; z-index: 14; font-size: 11.5px; box-shadow: 0 12px 32px rgba(0,0,0,.44); }
  .clip-menu.open { display: flex; }
  .clip-menu-hdr { padding: 3px 8px 5px; font-size: 10px; font-weight: 700; letter-spacing: .06em; text-transform: uppercase; color: rgba(226,232,240,.52); }
  .clip-menu button { width: 100%; text-align: left; padding: 6px 8px; border-radius: 7px; border: 0; background: transparent; color: rgba(241,245,249,.9); font: inherit; cursor: pointer; display: flex; align-items: center; justify-content: space-between; gap: 8px; transition: background 0.14s ease, color 0.14s ease; }
  .clip-menu button:hover { background: rgba(255,255,255,.10); color: #fff; }
  .clip-menu button.primary { color: #ffe08a; font-weight: 600; }
  .clip-menu button.primary:hover { background: rgba(245,197,66,.20); color: #fef3c7; }
  .clip-menu button.active { background: rgba(245,197,66,.16); color: #ffe08a; font-weight: 600; }
  .clip-menu button .ind { width: 6px; height: 6px; border-radius: 50%; background: transparent; flex-shrink: 0; }
  .clip-menu button.active .ind { background: #f5c542; box-shadow: 0 0 6px rgba(245,197,66,.85); }
  .clip-menu .sep { height: 1px; background: rgba(255,255,255,.09); margin: 3px 4px; }
  .clip-toast { position: fixed; top: 44px; left: 50%; transform: translateX(-50%); max-width: calc(100vw - 24px); overflow: hidden; text-overflow: ellipsis; background: rgba(10, 12, 18, .66); backdrop-filter: blur(20px) saturate(150%); -webkit-backdrop-filter: blur(20px) saturate(150%); border: 1px solid rgba(245,197,66,.38); color: #fef3c7; border-radius: 999px; padding: 5px 13px; font-size: 11px; font-weight: 600; pointer-events: none; opacity: 0; transition: opacity 0.18s ease, transform 0.18s ease; z-index: 15; white-space: nowrap; box-shadow: 0 8px 24px rgba(0,0,0,.36); }
  .clip-toast.show { opacity: 1; }
  .hud { position: fixed; bottom: 8px; left: 8px; right: 8px; max-width: min(360px, calc(100vw - 16px)); max-height: calc(100vh - 54px); overflow: auto; background: rgba(10, 12, 18, .62); backdrop-filter: blur(22px) saturate(145%); -webkit-backdrop-filter: blur(22px) saturate(145%); border: 1px solid rgba(255,255,255,.11); border-radius: 11px; padding: 9px 11px; font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: 10.5px; line-height: 1.55; display: none; z-index: 12; user-select: text; box-shadow: 0 12px 30px rgba(0,0,0,.40); }
  .hud.open { display: block; }
  .muted { color: rgba(148,163,184,.92); }
  .warn { color: #fbbf24; }
  .err { color: #f87171; }
  .ok { color: #4ade80; }
  .copy-btn { margin-top: 6px; padding: 4px 9px; border-radius: 7px; border: 1px solid rgba(245,197,66,.36); background: rgba(245,197,66,.12); color: #ffe08a; font-family: system-ui, sans-serif; font-size: 10.5px; font-weight: 600; cursor: pointer; transition: background 0.14s ease, color 0.14s ease; }
  .copy-btn:hover { background: rgba(245,197,66,.86); color: #161105; }
</style>
</head>
<body class="show-status">
  <div id="stage" class="stage">
    <video id="v" autoplay playsinline></video>
    <canvas id="c"></canvas>
  </div>
  <div class="bar">
    <div class="pill"><span id="dot" class="dot"></span><span id="status">Conectando…</span></div>
    <div class="bar-actions">
      <button id="zoomBadge" class="zoom-badge" title="Restablecer zoom (0 o doble clic)" aria-label="Restablecer zoom">1.0×</button>
      <button id="clipBtn" class="icon-btn" title="Clips instantáneos (clic: guardar / clic derecho: opciones)" aria-label="Clips">
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <circle cx="6" cy="6" r="3"></circle>
          <circle cx="6" cy="18" r="3"></circle>
          <line x1="20" y1="4" x2="8.12" y2="15.88"></line>
          <line x1="14.47" y1="14.48" x2="20" y2="20"></line>
          <line x1="8.12" y1="8.12" x2="12" y2="12"></line>
        </svg>
      </button>
      <button id="hudBtn" class="icon-btn" title="Estadísticas y diagnóstico" aria-label="Estadísticas">
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round">
          <line x1="6" y1="20" x2="6" y2="14"></line>
          <line x1="12" y1="20" x2="12" y2="6"></line>
          <line x1="18" y1="20" x2="18" y2="10"></line>
        </svg>
      </button>
    </div>
  </div>
  <div id="clipMenu" class="clip-menu" role="menu">
    <div class="clip-menu-hdr">Clips</div>
    <button data-clip-save="1" class="primary" role="menuitem"><span>Guardar clip ahora</span></button>
    <div class="sep"></div>
    <button data-clip-sec="0" role="menuitem"><span>Desactivado</span><span class="ind"></span></button>
    <button data-clip-sec="30" role="menuitem"><span>Últimos 30 s</span><span class="ind"></span></button>
    <button data-clip-sec="60" role="menuitem"><span>Último minuto</span><span class="ind"></span></button>
    <button data-clip-sec="120" role="menuitem"><span>Últimos 2 minutos</span><span class="ind"></span></button>
    <div class="sep"></div>
    <button data-clip-folder="1" id="clipFolderBtn" style="display:none" role="menuitem"><span>Abrir carpeta de clips</span></button>
  </div>
  <div id="clipToast" class="clip-toast"></div>
  <div id="hud" class="hud">
    <div id="hudBody"></div>
    <button id="sseCopyDiag" class="copy-btn">Copiar diagnóstico</button>
  </div>
<script>
(() => {
  const qs = new URLSearchParams(location.search);
  const room = qs.get("room") || "";
  const token = qs.get("token") || "";
  const name = qs.get("name") || "Espectador";
  const strictP2p = qs.get("mode") === "p2p";
  const stage = document.getElementById("stage");
  const zoomBadge = document.getElementById("zoomBadge");
  const video = document.getElementById("v");
  const canvas = document.getElementById("c");
  const ctx = canvas.getContext("2d");
  const statusEl = document.getElementById("status");
  const dot = document.getElementById("dot");
  const hud = document.getElementById("hud");
  const hudBody = document.getElementById("hudBody");
  const hudBtn = document.getElementById("hudBtn");
  const clipBtn = document.getElementById("clipBtn");
  const clipMenu = document.getElementById("clipMenu");
  const clipFolderBtn = document.getElementById("clipFolderBtn");
  const clipToast = document.getElementById("clipToast");
  const isEmbedded = (() => { try { return window.parent && window.parent !== window; } catch { return false; } })();
  if (isEmbedded && clipFolderBtn) clipFolderBtn.style.display = "flex";
  const wsProto = location.protocol === "https:" ? "wss:" : "ws:";
  const wsUrl = `${wsProto}//${location.host}/ws?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}&role=viewer&name=${encodeURIComponent(name)}`;

  // ---------- Hybrid RAM (300 MB default) -> Disk Spill Clip Buffer w/ Adaptive Slow-Disk Cushion ----------
  const CLIP_BASE_CUSHION = 16 * 1024 * 1024;
  const CLIP_MAX_CUSHION = 128 * 1024 * 1024;
  const clipCfg = {
    enabled: qs.get("clips") === "1",
    durationSec: [30, 60, 120].includes(Number(qs.get("clipSec"))) ? Number(qs.get("clipSec")) : 60,
    ramLimitBytes: Math.max(64, Math.min(1024, Number(qs.get("clipRam")) || 300)) * 1024 * 1024,
    diskSpill: qs.get("clipSpill") !== "0"
  };
  let clipToastTimer = null;
  function showClipToast(msg) {
    if (!clipToast) return;
    clipToast.textContent = msg;
    clipToast.classList.add("show");
    if (clipToastTimer) clearTimeout(clipToastTimer);
    clipToastTimer = setTimeout(() => clipToast.classList.remove("show"), 2600);
  }
  function updateClipMenuUi() {
    if (!clipBtn || !clipMenu) return;
    clipBtn.classList.toggle("clip-on", clipCfg.enabled);
    clipMenu.querySelectorAll("[data-clip-sec]").forEach(el => {
      const v = Number(el.getAttribute("data-clip-sec"));
      el.classList.toggle("active", (v === 0 && !clipCfg.enabled) || (clipCfg.enabled && v === clipCfg.durationSec));
    });
    const saveEl = clipMenu.querySelector("[data-clip-save]");
    if (saveEl) saveEl.style.display = clipCfg.enabled ? "flex" : "none";
  }

  // Native Electron postMessage RPC bridge for zero-copy disk spill when embedded in Discord
  const clipPendingReqs = new Map();
  let clipReqSeq = 1;
  window.addEventListener("message", ev => {
    if (isEmbedded && ev.source !== window.parent) return;
    const d = ev && ev.data;
    if (!d || typeof d !== "object" || !d.reqId) return;
    if (d.type === "sse-clip-reply") {
      const entry = clipPendingReqs.get(d.reqId);
      if (entry) { clipPendingReqs.delete(d.reqId); clearTimeout(entry.timer); entry.resolve(d.result || { ok: false }); }
    }
  });
  function clearPendingClipReqs() {
    for (const [id, entry] of clipPendingReqs.entries()) {
      clearTimeout(entry.timer);
      entry.resolve({ ok: false, error: "cancelled" });
      clipPendingReqs.delete(id);
    }
  }
  function clipNativeCall(type, payload, transfers, timeoutMs) {
    return new Promise(resolve => {
      if (!isEmbedded) { resolve({ ok: false, error: "not_embedded" }); return; }
      const reqId = `c${clipReqSeq++}`;
      const timer = setTimeout(() => {
        const e = clipPendingReqs.get(reqId);
        if (e) {
          clipPendingReqs.delete(reqId);
          e.resolve({ ok: false, error: "timeout" });
        }
      }, timeoutMs || 15000);
      clipPendingReqs.set(reqId, { timer, resolve });
      try {
        window.parent.postMessage({ ...payload, type, reqId }, "*", transfers || []);
      } catch {
        clearTimeout(timer);
        clipPendingReqs.delete(reqId);
        resolve({ ok: false, error: "post_failed" });
      }
    });
  }

  // Standalone browser OPFS spill backend (with orphan sweep for sessions > 6h)
  let opfsDir = null;
  const OPFS_ORPHAN_MS = 6 * 60 * 60 * 1000;
  function makeClipSessionId() {
    return `s${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`;
  }
  async function initOpfsSpool(sid) {
    try {
      if (!navigator.storage || !navigator.storage.getDirectory) return false;
      const root = await navigator.storage.getDirectory();
      if (typeof root.entries === "function") {
        const now = Date.now();
        for await (const [entryName] of root.entries()) {
          if (!entryName.startsWith("sse-clips-s") || entryName === `sse-clips-${sid}`) continue;
          const m = entryName.match(/^sse-clips-s([0-9a-z]+)_/);
          if (m) {
            const ts = parseInt(m[1], 36);
            if (Number.isFinite(ts) && now - ts > OPFS_ORPHAN_MS) {
              root.removeEntry(entryName, { recursive: true }).catch(() => {});
            }
          }
        }
      }
      opfsDir = await root.getDirectoryHandle(`sse-clips-${sid}`, { create: true });
      return true;
    } catch { opfsDir = null; return false; }
  }
  async function opfsCleanup(sid) {
    try {
      if (!navigator.storage || !navigator.storage.getDirectory) return;
      const root = await navigator.storage.getDirectory();
      await root.removeEntry(`sse-clips-${sid}`, { recursive: true });
    } catch {}
    opfsDir = null;
  }

  const clipState = {
    generation: 1,
    sessionId: makeClipSessionId(),
    nextChunkId: 1,
    diskBackend: "none",
    diskReady: false,
    diskInitPromise: null,
    segments: [],
    pinnedIds: new Set(),
    ramBytes: 0,
    spillingBytes: 0,
    diskBytes: 0,
    spillBusy: false,
    saving: false,
    incomingSamples: [],
    diskThroughputEwma: 0,
    writeLatencyEwmaMs: 0,
    cushionTargetBytes: CLIP_BASE_CUSHION,
    slowDisk: false,
    droppedForSlowDisk: 0,
    recorder: null,
    webmInit: null,
    webmVideoTrack: 1,
    webmPending: new Uint8Array(0),
    webmCurClusterParts: [],
    webmCurClusterBytes: 0,
    webmCurClusterTsMs: 0,
    webmCurClusterTcMs: 0,
    webmCurClusterHasKey: false,
    relayGopEntries: [],
    relayGopBytes: 0,
    relayGopStartMs: 0,
    relayGopStartPtsUs: 0
  };

  function resetClipDiskState() {
    clipState.generation++;
    const oldSid = clipState.sessionId;
    const oldBackend = clipState.diskBackend;
    if (oldBackend === "native") {
      clipNativeCall("sse-clip-cleanup", { sessionId: oldSid }, [], 3000).catch(() => {});
    } else if (oldBackend === "opfs") {
      opfsCleanup(oldSid).catch(() => {});
    }
    clearPendingClipReqs();
    clipState.diskBackend = "none";
    clipState.segments = [];
    clipState.pinnedIds.clear();
    clipState.ramBytes = 0;
    clipState.spillingBytes = 0;
    clipState.diskBytes = 0;
    clipState.spillBusy = false;
    clipState.droppedForSlowDisk = 0;
    clipState.incomingSamples = [];
    clipState.diskThroughputEwma = 0;
    clipState.writeLatencyEwmaMs = 0;
    clipState.cushionTargetBytes = CLIP_BASE_CUSHION;
    clipState.slowDisk = false;
    clipState.diskReady = false;
    clipState.diskInitPromise = null;
    clipState.webmInit = null;
    clipState.webmPending = new Uint8Array(0);
    clipState.webmCurClusterParts = [];
    clipState.webmCurClusterBytes = 0;
    clipState.webmCurClusterTsMs = 0;
    clipState.webmCurClusterTcMs = 0;
    clipState.webmCurClusterHasKey = false;
    clipState.relayGopEntries = [];
    clipState.relayGopBytes = 0;
    clipState.relayGopStartMs = 0;
    clipState.sessionId = makeClipSessionId();
  }

  function ensureClipDiskReady() {
    if (!clipCfg.diskSpill) return Promise.resolve(false);
    if (clipState.diskReady) return Promise.resolve(clipState.diskBackend !== "none");
    if (clipState.diskInitPromise) return clipState.diskInitPromise;
    const gen = clipState.generation;
    const sid = clipState.sessionId;
    clipState.diskInitPromise = (async () => {
      if (isEmbedded) {
        const res = await clipNativeCall("sse-clip-init", { sessionId: sid }, [], 5000);
        if (gen !== clipState.generation) return false;
        if (res && res.ok) {
          clipState.diskBackend = "native";
          clipState.diskReady = true;
          return true;
        }
      }
      const okOpfs = await initOpfsSpool(sid);
      if (gen !== clipState.generation) {
        if (okOpfs) opfsCleanup(sid).catch(() => {});
        return false;
      }
      clipState.diskBackend = okOpfs ? "opfs" : "none";
      clipState.diskReady = true;
      return okOpfs;
    })();
    return clipState.diskInitPromise;
  }

  function calcIncomingBps() {
    const now = performance.now();
    const cutoff = now - 5000;
    while (clipState.incomingSamples.length && clipState.incomingSamples[0].t < cutoff) {
      clipState.incomingSamples.shift();
    }
    let total = 0;
    for (const s of clipState.incomingSamples) total += s.bytes;
    return total / 5;
  }

  function refreshCushionMetrics() {
    const incBps = calcIncomingBps();
    const hasSample = clipState.diskThroughputEwma > 0;
    const lowTp = hasSample && incBps > 0 && clipState.diskThroughputEwma < incBps * 1.5;
    const hiLat = clipState.writeLatencyEwmaMs > 250;
    if (!lowTp && !hiLat) {
      clipState.slowDisk = false;
      clipState.cushionTargetBytes = Math.max(
        CLIP_BASE_CUSHION,
        Math.round(clipState.cushionTargetBytes * 0.9 + CLIP_BASE_CUSHION * 0.1)
      );
      return;
    }
    clipState.slowDisk = true;
    const deficit = Math.max(0, incBps * 1.3 - (hasSample ? clipState.diskThroughputEwma : 0));
    const latPenalty = hiLat ? Math.min(CLIP_MAX_CUSHION - CLIP_BASE_CUSHION, Math.round(((clipState.writeLatencyEwmaMs - 250) / 1000) * Math.max(incBps, 4e6))) : 0;
    const raw = CLIP_BASE_CUSHION + Math.round(deficit * 8) + latPenalty;
    clipState.cushionTargetBytes = Math.max(CLIP_BASE_CUSHION, Math.min(CLIP_MAX_CUSHION, raw));
  }

  function removeClipSegment(idx) {
    const seg = clipState.segments[idx];
    if (!seg || clipState.pinnedIds.has(seg.id)) return false;
    clipState.segments.splice(idx, 1);
    if (seg.storage === "ram") clipState.ramBytes = Math.max(0, clipState.ramBytes - seg.bytes);
    else if (seg.storage === "spilling") clipState.spillingBytes = Math.max(0, clipState.spillingBytes - seg.bytes);
    else if (seg.storage === "disk") {
      clipState.diskBytes = Math.max(0, clipState.diskBytes - seg.bytes);
      if (clipState.diskBackend === "native") {
        clipNativeCall("sse-clip-delete", { sessionId: clipState.sessionId, chunkId: seg.id }, [], 3000).catch(() => {});
      } else if (clipState.diskBackend === "opfs" && opfsDir) {
        opfsDir.removeEntry(`seg_${seg.id}.bin`).catch(() => {});
      }
    }
    seg.data = null;
    return true;
  }

  function evictExpiredClipSegments(nowMs) {
    const keepMs = (clipCfg.durationSec + 12) * 1000;
    while (clipState.segments.length > 2 && nowMs - clipState.segments[0].tsMs > keepMs) {
      if (clipState.segments[0].storage === "spilling" || clipState.pinnedIds.has(clipState.segments[0].id)) break;
      if (!removeClipSegment(0)) break;
    }
  }

  async function pumpClipSpillQueue() {
    if (clipState.spillBusy || clipState.saving) return;
    if (clipState.ramBytes <= clipCfg.ramLimitBytes) return;
    const gen = clipState.generation;
    const canDisk = clipCfg.diskSpill && (await ensureClipDiskReady());
    if (gen !== clipState.generation) return;
    if (!canDisk) {
      while (clipState.ramBytes > clipCfg.ramLimitBytes && clipState.segments.length > 1) {
        const idx = clipState.segments.findIndex(s => !clipState.pinnedIds.has(s.id));
        if (idx < 0 || !removeClipSegment(idx)) break;
      }
      return;
    }
    while (clipState.spillingBytes + Math.max(0, clipState.ramBytes - clipCfg.ramLimitBytes) > CLIP_MAX_CUSHION && clipState.segments.length > 1) {
      const oldestRam = clipState.segments.findIndex(s => s.storage === "ram" && !clipState.pinnedIds.has(s.id));
      if (oldestRam < 0 || !removeClipSegment(oldestRam)) break;
      clipState.droppedForSlowDisk++;
    }
    if (clipState.ramBytes <= clipCfg.ramLimitBytes) return;
    const cand = clipState.segments.find(s => s.storage === "ram" && s.data);
    if (!cand || !cand.data) return;

    clipState.spillBusy = true;
    cand.storage = "spilling";
    clipState.ramBytes = Math.max(0, clipState.ramBytes - cand.bytes);
    clipState.spillingBytes += cand.bytes;
    const sid = clipState.sessionId;
    let ok = false;
    let writeMs = 0;
    let throughputBps = 0;
    try {
      if (clipState.diskBackend === "native") {
        const copy = cand.data.slice();
        const res = await clipNativeCall(
          "sse-clip-spill",
          { sessionId: sid, chunkId: cand.id, data: copy.buffer },
          [copy.buffer],
          20000
        );
        ok = Boolean(res && res.ok);
        writeMs = Number(res && res.writeMs || 0);
        throughputBps = Number(res && res.throughputBps || 0);
      } else if (clipState.diskBackend === "opfs" && opfsDir) {
        const t0 = performance.now();
        const fh = await opfsDir.getFileHandle(`seg_${cand.id}.bin`, { create: true });
        const writable = await fh.createWritable();
        await writable.write(cand.data);
        await writable.close();
        writeMs = Math.max(0.25, performance.now() - t0);
        throughputBps = (cand.bytes * 1000) / writeMs;
        ok = true;
      }
    } catch { ok = false; }

    if (gen !== clipState.generation) return;
    clipState.spillingBytes = Math.max(0, clipState.spillingBytes - cand.bytes);
    if (ok && clipState.segments.includes(cand)) {
      cand.storage = "disk";
      cand.data = null;
      clipState.diskBytes += cand.bytes;
      const a = 0.3;
      clipState.writeLatencyEwmaMs = clipState.writeLatencyEwmaMs ? (clipState.writeLatencyEwmaMs * (1 - a) + writeMs * a) : writeMs;
      clipState.diskThroughputEwma = clipState.diskThroughputEwma ? (clipState.diskThroughputEwma * (1 - a) + throughputBps * a) : throughputBps;
      refreshCushionMetrics();
    } else if (clipState.segments.includes(cand)) {
      cand.storage = "ram";
      clipState.ramBytes += cand.bytes;
      while (clipState.ramBytes > clipCfg.ramLimitBytes && clipState.segments.length > 1) {
        const idx = clipState.segments.findIndex(s => !clipState.pinnedIds.has(s.id));
        if (idx < 0 || !removeClipSegment(idx)) break;
      }
    }
    clipState.spillBusy = false;
    if (!clipState.saving && clipState.ramBytes > clipCfg.ramLimitBytes) {
      setTimeout(() => { if (gen === clipState.generation) pumpClipSpillQueue(); }, 10);
    }
  }

  function pushClipSegment(bytesU8, tsMs, durMs, extra) {
    if (!clipCfg.enabled || !bytesU8 || !bytesU8.byteLength) return;
    const seg = {
      id: clipState.nextChunkId++,
      tsMs,
      durMs: Math.max(0, durMs || 0),
      bytes: bytesU8.byteLength,
      storage: "ram",
      data: bytesU8,
      baseTcMs: extra && extra.baseTcMs != null ? extra.baseTcMs : 0
    };
    clipState.segments.push(seg);
    clipState.ramBytes += seg.bytes;
    clipState.incomingSamples.push({ t: performance.now(), bytes: seg.bytes });
    refreshCushionMetrics();
    evictExpiredClipSegments(tsMs);
    if (clipState.ramBytes > clipCfg.ramLimitBytes) {
      pumpClipSpillQueue();
    }
  }

  // ---------- Relay Zero-CPU SGOP Packet Capture ----------
  function flushRelayGop(nowMs) {
    const entries = clipState.relayGopEntries;
    if (!entries.length) return;
    let total = 10;
    for (const e of entries) total += 14 + e.data.byteLength;
    const out = new Uint8Array(total);
    const dv = new DataView(out.buffer);
    out[0] = 0x53; out[1] = 0x47; out[2] = 0x4F; out[3] = 0x50; // "SGOP"
    out[4] = 1; out[5] = 0;
    dv.setUint32(6, entries.length, true);
    let pos = 10;
    for (const e of entries) {
      out[pos] = e.kind;
      out[pos + 1] = e.isKey ? 1 : 0;
      dv.setBigUint64(pos + 2, BigInt(Math.max(0, Math.round(e.ptsUs))), true);
      dv.setUint32(pos + 10, e.data.byteLength, true);
      out.set(e.data, pos + 14);
      pos += 14 + e.data.byteLength;
    }
    const startMs = clipState.relayGopStartMs || nowMs;
    clipState.relayGopEntries = [];
    clipState.relayGopBytes = 0;
    clipState.relayGopStartMs = nowMs;
    pushClipSegment(out, startMs, nowMs - startMs);
  }

  function recordRelayPacketForClip(kind, isKey, ptsUs, payloadU8) {
    if (!clipCfg.enabled || !relayMode) return;
    const nowMs = Date.now();
    if (kind === 0 && isKey && clipState.relayGopEntries.length > 0) {
      const elapsed = nowMs - (clipState.relayGopStartMs || nowMs);
      if (elapsed >= 900 || clipState.relayGopBytes >= 12 * 1024 * 1024) {
        flushRelayGop(nowMs);
      }
    }
    if (clipState.relayGopEntries.length === 0) {
      // Only begin a new GOP on a video keyframe so every segment is cleanly decodable
      if (!(kind === 0 && isKey)) return;
      clipState.relayGopStartMs = nowMs;
      clipState.relayGopStartPtsUs = ptsUs;
    }
    const copy = new Uint8Array(payloadU8.byteLength);
    copy.set(payloadU8);
    clipState.relayGopEntries.push({ kind, isKey, ptsUs, data: copy });
    clipState.relayGopBytes += copy.byteLength + 14;
    if (clipState.relayGopBytes >= 24 * 1024 * 1024) {
      flushRelayGop(nowMs);
    }
  }

  // ---------- WebM EBML Helpers for P2P/Swarm MediaRecorder Capture ----------
  function ebmlReadVint(u8, pos, maskLen) {
    if (pos >= u8.length) return null;
    const f = u8[pos]; if (!f) return null;
    let len = 1, mask = 0x80;
    while (len <= 8 && (f & mask) === 0) { len++; mask >>= 1; }
    if (len > 8 || pos + len > u8.length) return null;
    let val = maskLen ? (f & (mask - 1)) : f;
    for (let i = 1; i < len; i++) val = val * 256 + u8[pos + i];
    return { val, len };
  }
  function findWebmVideoTrackNum(initU8) {
    for (let i = 0; i + 8 < initU8.length; i++) {
      // TrackEntry (0xAE) -> scan briefly for TrackNumber (0xD7) and TrackType (0x83) === 1 (video)
      if (initU8[i] === 0xAE) {
        const sz = ebmlReadVint(initU8, i + 1, true);
        if (!sz || sz.val <= 0 || sz.val > 512) continue;
        const end = Math.min(initU8.length, i + 1 + sz.len + sz.val);
        let p = i + 1 + sz.len, tNum = 0, tType = 0;
        while (p + 2 < end) {
          const eid = ebmlReadVint(initU8, p, false);
          if (!eid) break;
          const esz = ebmlReadVint(initU8, p + eid.len, true);
          if (!esz) break;
          const dp = p + eid.len + esz.len;
          if (eid.val === 0xD7 && esz.val === 1 && dp < end) tNum = initU8[dp];
          if (eid.val === 0x83 && esz.val === 1 && dp < end) tType = initU8[dp];
          if (esz.val <= 0 || dp + esz.val > end) break;
          p = dp + esz.val;
        }
        if (tType === 1 && tNum > 0) return tNum;
      }
    }
    return 1;
  }
  function inspectWebmClusterHeader(clusterU8, videoTrackNum) {
    let tcMs = 0, hasKey = false;
    const sz = ebmlReadVint(clusterU8, 4, true);
    if (!sz) return { tcMs, hasKey };
    let p = 4 + sz.len;
    const end = Math.min(clusterU8.length, p + 16384);
    while (p + 3 < end) {
      const eid = ebmlReadVint(clusterU8, p, false);
      if (!eid) break;
      const esz = ebmlReadVint(clusterU8, p + eid.len, true);
      if (!esz) break;
      const dp = p + eid.len + esz.len;
      if (eid.val === 0xE7 && esz.val >= 1 && esz.val <= 8 && dp + esz.val <= clusterU8.length) {
        let v = 0;
        for (let k = 0; k < esz.val; k++) v = v * 256 + clusterU8[dp + k];
        tcMs = v;
      } else if (eid.val === 0xA3 && dp + 4 <= clusterU8.length) {
        const tv = ebmlReadVint(clusterU8, dp, true);
        if (tv && tv.val === videoTrackNum && dp + tv.len + 3 <= clusterU8.length) {
          const flags = clusterU8[dp + tv.len + 2];
          if ((flags & 0x80) !== 0) { hasKey = true; break; }
        }
      }
      if (esz.val <= 0 || dp + esz.val > clusterU8.length) break;
      p = dp + esz.val;
    }
    return { tcMs, hasKey };
  }
  function patchWebmTimecodeInPlace(chunk, baseMs) {
    if (!baseMs || baseMs <= 0) return;
    const b = BigInt(Math.round(baseMs));
    let i = 0;
    while (i + 10 < chunk.length) {
      if (chunk[i] === 0x1F && chunk[i+1] === 0x43 && chunk[i+2] === 0xB6 && chunk[i+3] === 0x75) {
        const cSz = ebmlReadVint(chunk, i + 4, true);
        if (!cSz) { i++; continue; }
        let p = i + 4 + cSz.len;
        const scanEnd = Math.min(chunk.length, p + 64);
        while (p + 3 < scanEnd) {
          const eid = ebmlReadVint(chunk, p, false);
          if (!eid) break;
          const esz = ebmlReadVint(chunk, p + eid.len, true);
          if (!esz) break;
          const dp = p + eid.len + esz.len;
          if (eid.val === 0xE7 && esz.val >= 1 && esz.val <= 8 && dp + esz.val <= chunk.length) {
            let cur = 0n;
            for (let k = 0; k < esz.val; k++) cur = (cur << 8n) | BigInt(chunk[dp + k]);
            const next = cur > b ? cur - b : 0n;
            for (let k = esz.val - 1; k >= 0; k--) chunk[dp + k] = Number((next >> BigInt((esz.val - 1 - k) * 8)) & 0xFFn);
            break;
          }
          if (esz.val <= 0 || dp + esz.val > scanEnd) break;
          p = dp + esz.val;
        }
        i = i + 4 + cSz.len;
      } else i++;
    }
  }
  function appendBytes(a, b) {
    if (!a.byteLength) return b;
    const out = new Uint8Array(a.byteLength + b.byteLength);
    out.set(a, 0); out.set(b, a.byteLength);
    return out;
  }
  function concatU8List(parts, total) {
    const out = new Uint8Array(total);
    let off = 0;
    for (const p of parts) { out.set(p, off); off += p.byteLength; }
    return out;
  }
  function findClusterMarker(u8, from) {
    for (let i = from; i + 4 <= u8.length; i++) {
      if (u8[i] === 0x1F && u8[i+1] === 0x43 && u8[i+2] === 0xB6 && u8[i+3] === 0x75) return i;
    }
    return -1;
  }
  function flushWebmCurCluster(nowMs) {
    if (!clipState.webmCurClusterParts.length || clipState.webmCurClusterBytes <= 0) return;
    const merged = concatU8List(clipState.webmCurClusterParts, clipState.webmCurClusterBytes);
    pushClipSegment(merged, clipState.webmCurClusterTsMs || nowMs, nowMs - (clipState.webmCurClusterTsMs || nowMs), { baseTcMs: clipState.webmCurClusterTcMs || 0 });
    clipState.webmCurClusterParts = [];
    clipState.webmCurClusterBytes = 0;
    clipState.webmCurClusterTsMs = nowMs;
    clipState.webmCurClusterTcMs = 0;
  }
  function ingestWebmChunk(rawU8) {
    let buf = appendBytes(clipState.webmPending, rawU8);
    if (buf.byteLength > 32 * 1024 * 1024 && !clipState.webmInit) {
      clipState.webmPending = new Uint8Array(0);
      return;
    }
    if (!clipState.webmInit) {
      const cPos = findClusterMarker(buf, 0);
      if (cPos < 0) { clipState.webmPending = buf; return; }
      clipState.webmInit = buf.slice(0, cPos);
      clipState.webmVideoTrack = findWebmVideoTrackNum(clipState.webmInit);
      buf = buf.slice(cPos);
    }
    let start = 0;
    while (true) {
      const next = findClusterMarker(buf, start + 4);
      if (next < 0) break;
      const cluster = buf.slice(start, next);
      const info = inspectWebmClusterHeader(cluster, clipState.webmVideoTrack);
      const nowMs = Date.now();
      if (info.hasKey && clipState.webmCurClusterParts.length > 0 && clipState.webmCurClusterBytes >= 512 * 1024) {
        flushWebmCurCluster(nowMs);
      }
      if (clipState.webmCurClusterParts.length === 0) {
        clipState.webmCurClusterTsMs = nowMs;
        clipState.webmCurClusterTcMs = info.tcMs;
        clipState.webmCurClusterHasKey = info.hasKey;
      }
      clipState.webmCurClusterParts.push(cluster);
      clipState.webmCurClusterBytes += cluster.byteLength;
      if (clipState.webmCurClusterBytes >= 16 * 1024 * 1024) {
        flushWebmCurCluster(nowMs);
      }
      start = next;
    }
    const rem = buf.slice(start);
    clipState.webmPending = rem.byteLength > 32 * 1024 * 1024 ? new Uint8Array(0) : rem;
  }

  function stopWebmRecorder() {
    if (clipState.recorder) {
      try { if (clipState.recorder.state !== "inactive") clipState.recorder.stop(); } catch {}
      clipState.recorder = null;
    }
  }
  function maybeStartClipRecorder() {
    if (!clipCfg.enabled || relayMode || clipState.recorder) return;
    if (!remoteStream || !remoteStream.getVideoTracks().length || typeof MediaRecorder === "undefined") return;
    const prefs = ["video/webm;codecs=h264,opus", "video/webm;codecs=vp9,opus", "video/webm;codecs=vp8,opus", "video/webm"];
    const mimeType = prefs.find(m => { try { return MediaRecorder.isTypeSupported(m); } catch { return false; } }) || "";
    const gen = clipState.generation;
    try {
      const rec = new MediaRecorder(remoteStream, mimeType ? { mimeType } : undefined);
      rec.ondataavailable = ev => {
        if (!ev.data || !ev.data.size || !clipCfg.enabled || gen !== clipState.generation) return;
        ev.data.arrayBuffer().then(ab => {
          if (gen === clipState.generation && clipCfg.enabled) ingestWebmChunk(new Uint8Array(ab));
        }).catch(() => {});
      };
      rec.onerror = () => { if (gen === clipState.generation) stopWebmRecorder(); };
      rec.start(1000);
      clipState.recorder = rec;
    } catch {}
  }

  // Browser-side standalone zero-CPU SGOP -> fMP4 muxer (used only when !isEmbedded in Relay mode)
  function browserBox(type, ...parts) {
    let sz = 8; for (const p of parts) sz += p.byteLength;
    const out = new Uint8Array(sz); const dv = new DataView(out.buffer);
    dv.setUint32(0, sz, false);
    for (let i = 0; i < 4; i++) out[4 + i] = type.charCodeAt(i);
    let o = 8; for (const p of parts) { out.set(p, o); o += p.byteLength; }
    return out;
  }
  function browserFullBox(type, v, f, ...parts) {
    const vf = new Uint8Array(4); new DataView(vf.buffer).setUint32(0, ((v & 255) << 24) | (f & 0xFFFFFF), false);
    return browserBox(type, vf, ...parts);
  }
  function splitNalsJs(ab) {
    const res = [];
    const find = from => {
      for (let p = from; p + 3 <= ab.length; p++) {
        if (ab[p] === 0 && ab[p+1] === 0) {
          if (ab[p+2] === 1) return { pos: p, len: 3 };
          if (p + 4 <= ab.length && ab[p+2] === 0 && ab[p+3] === 1) return { pos: p, len: 4 };
        }
      }
      return null;
    };
    let cur = find(0);
    while (cur) {
      const s = cur.pos + cur.len;
      const nx = find(s);
      const e = nx ? nx.pos : ab.length;
      if (e > s) res.push(ab.subarray(s, e));
      cur = nx;
    }
    return res;
  }
  function remuxSgopChunksToMp4Blob(chunks, width, height) {
    let hasAudio = false;
    for (const buf of chunks) {
      if (buf.length < 10 || buf[0] !== 0x53 || buf[1] !== 0x47 || buf[2] !== 0x4F || buf[3] !== 0x50) continue;
      const dv = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
      const cnt = dv.getUint32(6, true);
      let pos = 10;
      for (let i = 0; i < cnt; i++) {
        if (pos + 14 > buf.length) break;
        const k = buf[pos], ln = dv.getUint32(pos + 10, true);
        pos += 14;
        if (pos + ln > buf.length) break;
        if (k === 1) { hasAudio = true; break; }
        pos += ln;
      }
      if (hasAudio) break;
    }
    let sps = null, pps = null, firstVUs = null, firstAUs = null, wroteHdr = false;
    let seq = 1, lastVDts = 0n, lastADts = 0n;
    const outParts = [];
    for (const buf of chunks) {
      if (buf.length < 10 || buf[0] !== 0x53 || buf[1] !== 0x47 || buf[2] !== 0x4F || buf[3] !== 0x50) continue;
      const dv = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
      const cnt = dv.getUint32(6, true);
      const vList = [], aList = [];
      let pos = 10;
      for (let i = 0; i < cnt; i++) {
        if (pos + 14 > buf.length) break;
        const k = buf[pos], fl = buf[pos+1], pts = Number(dv.getBigUint64(pos+2, true)), ln = dv.getUint32(pos+10, true);
        pos += 14; if (pos + ln > buf.length) break;
        const d = buf.subarray(pos, pos + ln); pos += ln;
        if (k === 0) vList.push({ isKey: (fl & 1) === 1, pts, d }); else if (k === 1) aList.push({ pts, d });
      }
      if (!vList.length) continue;
      const avccList = [];
      for (const vs of vList) {
        const nals = splitNalsJs(vs.d);
        const keep = []; let tot = 0;
        for (const n of nals) {
          const nt = n[0] & 0x1F;
          if (nt === 7 && !sps) sps = n; else if (nt === 8 && !pps) pps = n;
          if (nt === 9) continue;
          const lb = new Uint8Array(4); new DataView(lb.buffer).setUint32(0, n.length, false);
          keep.push(lb, n); tot += 4 + n.length;
        }
        if (tot > 0) avccList.push({ avcc: concatU8List(keep, tot), isKey: vs.isKey, pts: vs.pts, dur: 1500 });
      }
      if (!avccList.length) continue;
      if (!wroteHdr) {
        if (!sps || !pps) continue;
        firstVUs = avccList[0].pts; firstAUs = aList.length > 0 ? aList[0].pts : firstVUs;
        const ftypB = new Uint8Array(20); const fd = new DataView(ftypB.buffer);
        [105,115,111,109].forEach((c,i) => ftypB[i]=c); fd.setUint32(4, 512, false);
        [105,115,111,109,105,115,111,53,97,118,99,49].forEach((c,i) => ftypB[8+i]=c);
        outParts.push(browserBox("ftyp", ftypB));
        const mvhd = new Uint8Array(96); const md = new DataView(mvhd.buffer);
        md.setUint32(8, 1000, false); md.setUint32(16, 0x10000, false); md.setUint16(20, 0x100, false);
        md.setUint32(32, 0x10000, false); md.setUint32(48, 0x10000, false); md.setUint32(64, 0x40000000, false);
        md.setUint32(92, hasAudio ? 3 : 2, false);
        const w = Math.max(16, Math.round(width || 1920)), h = Math.max(16, Math.round(height || 1080));
        const tkV = new Uint8Array(80); const tvd = new DataView(tkV.buffer);
        tvd.setUint32(8, 1, false); tvd.setUint32(36, 0x10000, false); tvd.setUint32(52, 0x10000, false); tvd.setUint32(68, 0x40000000, false);
        tvd.setUint32(72, (w << 16) >>> 0, false); tvd.setUint32(76, (h << 16) >>> 0, false);
        const mdhV = new Uint8Array(20); new DataView(mdhV.buffer).setUint32(8, 90000, false);
        const hdlV = new Uint8Array(33); "vide".split("").forEach((c,i)=>hdlV[4+i]=c.charCodeAt(0)); "VideoHandler\0".split("").forEach((c,i)=>hdlV[20+i]=c.charCodeAt(0));
        const dref = browserFullBox("dref", 0, 0, new Uint8Array([0,0,0,1]), browserFullBox("url ", 0, 1));
        const avc1B = new Uint8Array(78); const a1d = new DataView(avc1B.buffer);
        a1d.setUint16(6, 1, false); a1d.setUint16(24, w, false); a1d.setUint16(26, h, false);
        a1d.setUint32(28, 0x480000, false); a1d.setUint32(32, 0x480000, false); a1d.setUint16(40, 1, false); a1d.setUint16(74, 24, false); a1d.setInt16(76, -1, false);
        const avcC = browserBox("avcC", new Uint8Array([1, sps[1]||0x4d, sps[2]||0, sps[3]||0x32, 0xff, 0xe1, sps.length>>8, sps.length&255]), sps, new Uint8Array([1, pps.length>>8, pps.length&255]), pps);
        const stblV = browserBox("stbl", browserFullBox("stsd", 0, 0, new Uint8Array([0,0,0,1]), browserBox("avc1", avc1B, avcC)), browserFullBox("stts",0,0,new Uint8Array(4)), browserFullBox("stsc",0,0,new Uint8Array(4)), browserFullBox("stsz",0,0,new Uint8Array(8)), browserFullBox("stco",0,0,new Uint8Array(4)));
        const trkV = browserBox("trak", browserFullBox("tkhd", 0, 3, tkV), browserBox("mdia", browserFullBox("mdhd",0,0,mdhV), browserFullBox("hdlr",0,0,hdlV), browserBox("minf", browserFullBox("vmhd",0,1,new Uint8Array(8)), browserBox("dinf",dref), stblV)));
        const trks = [trkV];
        const trexV = new Uint8Array(20); new DataView(trexV.buffer).setUint32(0, 1, false); new DataView(trexV.buffer).setUint32(4, 1, false);
        const trexes = [browserFullBox("trex", 0, 0, trexV)];
        if (hasAudio) {
          const tkA = new Uint8Array(80); const tad = new DataView(tkA.buffer);
          tad.setUint32(8, 2, false); tad.setUint16(32, 0x100, false); tad.setUint32(36, 0x10000, false); tad.setUint32(52, 0x10000, false); tad.setUint32(68, 0x40000000, false);
          const mdhA = new Uint8Array(20); new DataView(mdhA.buffer).setUint32(8, 48000, false);
          const hdlA = new Uint8Array(33); "soun".split("").forEach((c,i)=>hdlA[4+i]=c.charCodeAt(0)); "SoundHandler\0".split("").forEach((c,i)=>hdlA[20+i]=c.charCodeAt(0));
          const opB = new Uint8Array(28); const opd = new DataView(opB.buffer); opd.setUint16(6,1,false); opd.setUint16(16,2,false); opd.setUint16(18,16,false); opd.setUint32(24,(48000<<16)>>>0,false);
          const dOps = new Uint8Array(11); dOps[1]=2; new DataView(dOps.buffer).setUint16(2,312,false); new DataView(dOps.buffer).setUint32(4,48000,false);
          const stblA = browserBox("stbl", browserFullBox("stsd",0,0,new Uint8Array([0,0,0,1]), browserBox("Opus",opB,browserBox("dOps",dOps))), browserFullBox("stts",0,0,new Uint8Array(4)), browserFullBox("stsc",0,0,new Uint8Array(4)), browserFullBox("stsz",0,0,new Uint8Array(8)), browserFullBox("stco",0,0,new Uint8Array(4)));
          trks.push(browserBox("trak", browserFullBox("tkhd",0,3,tkA), browserBox("mdia", browserFullBox("mdhd",0,0,mdhA), browserFullBox("hdlr",0,0,hdlA), browserBox("minf", browserFullBox("smhd",0,0,new Uint8Array(4)), browserBox("dinf",dref), stblA))));
          const trexA = new Uint8Array(20); new DataView(trexA.buffer).setUint32(0, 2, false); new DataView(trexA.buffer).setUint32(4, 1, false);
          trexes.push(browserFullBox("trex", 0, 0, trexA));
        }
        outParts.push(browserBox("moov", browserFullBox("mvhd", 0, 0, mvhd), ...trks, browserBox("mvex", ...trexes)));
        wroteHdr = true;
      }
      for (let i = 0; i < avccList.length; i++) {
        if (i + 1 < avccList.length) avccList[i].dur = Math.max(1, Math.round((Math.max(1000, Math.min(250000, avccList[i+1].pts - avccList[i].pts)) * 90000) / 1e6));
        else if (i > 0) avccList[i].dur = avccList[i-1].dur;
      }
      const vBase = BigInt(Math.max(Number(lastVDts), Math.round((Math.max(0, avccList[0].pts - firstVUs) * 90000) / 1e6)));
      lastVDts = vBase + BigInt(avccList.reduce((a, s) => a + s.dur, 0));
      const mfhdB = new Uint8Array(4); new DataView(mfhdB.buffer).setUint32(0, seq++, false);
      const mfhd = browserFullBox("mfhd", 0, 0, mfhdB);
      const vTfhdB = new Uint8Array(4); new DataView(vTfhdB.buffer).setUint32(0, 1, false);
      const vTfdtB = new Uint8Array(8); new DataView(vTfdtB.buffer).setBigUint64(0, vBase, false);
      const vTrunB = new Uint8Array(8 + avccList.length * 12); const vtd = new DataView(vTrunB.buffer);
      vtd.setUint32(0, avccList.length, false);
      for (let i = 0; i < avccList.length; i++) {
        const s = avccList[i];
        vtd.setUint32(8 + i * 12, s.dur, false);
        vtd.setUint32(12 + i * 12, s.avcc.length, false);
        vtd.setUint32(16 + i * 12, s.isKey ? 0x02000000 : 0x01010000, false);
      }
      const vTraf = browserBox("traf", browserFullBox("tfhd", 0, 0x020000, vTfhdB), browserFullBox("tfdt", 1, 0, vTfdtB), browserFullBox("trun", 0, 0x000701, vTrunB));
      const trafs = [vTraf];
      const aItems = [];
      if (hasAudio && aList.length) {
        if (firstAUs === null) firstAUs = aList[0].pts;
        const aBase = BigInt(Math.max(Number(lastADts), Math.round((Math.max(0, aList[0].pts - firstAUs) * 48000) / 1e6)));
        for (let i = 0; i < aList.length; i++) {
          const dur = i + 1 < aList.length ? Math.max(120, Math.round((Math.max(2500, Math.min(120000, aList[i+1].pts - aList[i].pts)) * 48000) / 1e6)) : 960;
          aItems.push({ d: aList[i].d, dur });
        }
        lastADts = aBase + BigInt(aItems.reduce((a, s) => a + s.dur, 0));
        const aTfhdB = new Uint8Array(4); new DataView(aTfhdB.buffer).setUint32(0, 2, false);
        const aTfdtB = new Uint8Array(8); new DataView(aTfdtB.buffer).setBigUint64(0, aBase, false);
        const aTrunB = new Uint8Array(8 + aItems.length * 8); const atd = new DataView(aTrunB.buffer);
        atd.setUint32(0, aItems.length, false);
        for (let i = 0; i < aItems.length; i++) { atd.setUint32(8 + i * 8, aItems[i].dur, false); atd.setUint32(12 + i * 8, aItems[i].d.length, false); }
        trafs.push(browserBox("traf", browserFullBox("tfhd", 0, 0x020000, aTfhdB), browserFullBox("tfdt", 1, 0, aTfdtB), browserFullBox("trun", 0, 0x000301, aTrunB)));
      }
      const moof = browserBox("moof", mfhd, ...trafs);
      const mdv = new DataView(moof.buffer);
      mdv.setInt32(84, moof.length + 8, false);
      const vTotalBytes = avccList.reduce((a, s) => a + s.avcc.length, 0);
      if (aItems.length) mdv.setInt32(8 + 16 + vTraf.length + 8 + 16 + 20 + 12 + 4, moof.length + 8 + vTotalBytes, false);
      const mdat = browserBox("mdat", ...avccList.map(s => s.avcc), ...aItems.map(s => s.d));
      outParts.push(moof, mdat);
    }
    return outParts.length ? new Blob(outParts, { type: "video/mp4" }) : null;
  }

  async function saveInstantClip() {
    if (clipState.saving) return;
    if (!clipCfg.enabled) { showClipToast("Activa la caché de clips primero"); return; }
    const nowMs = Date.now();
    if (relayMode && clipState.relayGopEntries.length > 0) flushRelayGop(nowMs);
    if (!relayMode && clipState.webmCurClusterParts.length > 0) flushWebmCurCluster(nowMs);
    const cutoffMs = nowMs - clipCfg.durationSec * 1000;
    const selected = clipState.segments.filter(s => s.tsMs + s.durMs >= cutoffMs);
    if (!selected.length) {
      showClipToast("Aún no hay suficientes datos en caché");
      return;
    }
    const gen = clipState.generation;
    clipState.saving = true;
    clipState.pinnedIds = new Set(selected.map(s => s.id));
    if (clipBtn) clipBtn.classList.add("clip-saving");
    showClipToast("Guardando clip…");
    try {
      const isRelayFormat = relayMode;
      const format = isRelayFormat ? "sgop-mp4" : "webm-clusters";
      const ext = isRelayFormat ? "mp4" : "webm";
      const baseTcMs = isRelayFormat ? 0 : (selected[0].baseTcMs || 0);
      if (isEmbedded) {
        const parts = [];
        for (const s of selected) {
          if (s.storage === "disk") parts.push({ kind: "disk", chunkId: s.id });
          else if (s.data) parts.push({ kind: "ram", data: s.data });
        }
        const res = await clipNativeCall("sse-clip-save", {
          sessionId: clipState.sessionId,
          hostName: hostLabel,
          ext,
          format,
          baseTimecodeMs: baseTcMs,
          videoWidth: relayW || 1920,
          videoHeight: relayH || 1080,
          initBytes: isRelayFormat ? null : clipState.webmInit,
          parts
        }, [], 60000);
        if (gen !== clipState.generation) return;
        if (res && res.ok) {
          const mb = ((res.sizeBytes || 0) / (1024 * 1024)).toFixed(1);
          showClipToast(`Clip guardado (${mb} MB)`);
          clipBtn.classList.add("clip-flash");
          setTimeout(() => clipBtn.classList.remove("clip-flash"), 900);
        } else {
          showClipToast(`Error guardando clip: ${res && res.error || "desconocido"}`);
        }
      } else {
        const rawChunks = [];
        for (const s of selected) {
          if (gen !== clipState.generation) return;
          if (s.storage === "disk" && opfsDir) {
            try {
              const fh = await opfsDir.getFileHandle(`seg_${s.id}.bin`);
              const f = await fh.getFile();
              rawChunks.push(new Uint8Array(await f.arrayBuffer()));
            } catch {}
          } else if (s.data) {
            rawChunks.push(s.data.slice());
          }
        }
        let blob = null;
        if (isRelayFormat) {
          blob = remuxSgopChunksToMp4Blob(rawChunks, relayW || 1920, relayH || 1080);
        } else if (clipState.webmInit) {
          for (const c of rawChunks) patchWebmTimecodeInPlace(c, baseTcMs);
          blob = new Blob([clipState.webmInit, ...rawChunks], { type: "video/webm" });
        }
        if (!blob) { showClipToast("No se pudo empaquetar el clip"); return; }
        const a = document.createElement("a");
        const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
        const safe = (hostLabel || "Stream").replace(/[^a-zA-Z0-9_-]+/g, "_").slice(0, 32);
        a.href = URL.createObjectURL(blob);
        a.download = `Clip_${safe}_${stamp}.${ext}`;
        document.body.appendChild(a); a.click(); a.remove();
        setTimeout(() => URL.revokeObjectURL(a.href), 5000);
        showClipToast(`Clip descargado (${(blob.size / (1024 * 1024)).toFixed(1)} MB)`);
        clipBtn.classList.add("clip-flash");
        setTimeout(() => clipBtn.classList.remove("clip-flash"), 900);
      }
    } finally {
      if (clipBtn) clipBtn.classList.remove("clip-saving");
      clipState.pinnedIds.clear();
      clipState.saving = false;
      if (gen === clipState.generation) {
        evictExpiredClipSegments(Date.now());
        if (clipState.ramBytes > clipCfg.ramLimitBytes) pumpClipSpillQueue();
      }
    }
  }

  function formatClipHudLine() {
    if (!clipCfg.enabled) return "";
    const ramMb = ((clipState.ramBytes + clipState.spillingBytes) / (1024 * 1024)).toFixed(0);
    const limMb = Math.round(clipCfg.ramLimitBytes / (1024 * 1024));
    const diskMb = (clipState.diskBytes / (1024 * 1024)).toFixed(0);
    const cushMb = (clipState.cushionTargetBytes / (1024 * 1024)).toFixed(0);
    const slowTag = clipState.slowDisk ? ` <span class="warn">• disco lento</span>` : "";
    const dropTag = clipState.droppedForSlowDisk > 0 ? ` • drop:${clipState.droppedForSlowDisk}` : "";
    return `<div><span class="muted">Clips (${clipCfg.durationSec}s):</span> ${ramMb}/${limMb} MB RAM • ${diskMb} MB disco (colchón ${cushMb} MB)${slowTag}${dropTag}</div>`;
  }

  function setClipDurationMode(sec) {
    if (sec === 0) {
      clipCfg.enabled = false;
      stopWebmRecorder();
      resetClipDiskState();
      showClipToast("Caché de clips desactivada");
    } else {
      const wasEnabled = clipCfg.enabled;
      clipCfg.enabled = true;
      clipCfg.durationSec = sec;
      if (!wasEnabled) {
        maybeStartClipRecorder();
        showClipToast(`Caché de clips activa (${sec}s)`);
      } else {
        evictExpiredClipSegments(Date.now());
        showClipToast(`Duración de clip: ${sec}s`);
      }
    }
    updateClipMenuUi();
  }

  if (clipBtn && clipMenu) {
    updateClipMenuUi();
    clipBtn.onclick = (e) => {
      e.stopPropagation();
      if (!clipCfg.enabled) {
        const open = clipMenu.classList.toggle("open");
        document.body.classList.toggle("clip-menu-open", open);
      } else {
        clipMenu.classList.remove("open");
        document.body.classList.remove("clip-menu-open");
        saveInstantClip();
      }
    };
    clipBtn.oncontextmenu = (e) => {
      e.preventDefault();
      e.stopPropagation();
      const open = clipMenu.classList.toggle("open");
      document.body.classList.toggle("clip-menu-open", open);
    };
    clipMenu.onclick = (e) => {
      e.stopPropagation();
      const btn = e.target && e.target.closest ? e.target.closest("button") : null;
      if (!btn) return;
      if (btn.hasAttribute("data-clip-save")) {
        clipMenu.classList.remove("open");
        document.body.classList.remove("clip-menu-open");
        saveInstantClip();
      } else if (btn.hasAttribute("data-clip-sec")) {
        setClipDurationMode(Number(btn.getAttribute("data-clip-sec")));
        clipMenu.classList.remove("open");
        document.body.classList.remove("clip-menu-open");
      } else if (btn.hasAttribute("data-clip-folder")) {
        clipNativeCall("sse-clip-open-folder", {}, [], 3000).catch(() => {});
        clipMenu.classList.remove("open");
        document.body.classList.remove("clip-menu-open");
      }
    };
  }
  // ---------- Discord-Native-Style Cursor-Centered Scroll Zoom & Pan ----------
  const ZOOM_MIN = 1;
  const ZOOM_MAX = 4;
  let zoomScale = 1;
  let panX = 0;
  let panY = 0;
  let isPanning = false;
  let panMoved = false;
  let suppressClickOnce = false;
  let panPointerId = null;
  let panStartX = 0;
  let panStartY = 0;
  let panOriginX = 0;
  let panOriginY = 0;

  function clampPan() {
    const w = window.innerWidth || 1;
    const h = window.innerHeight || 1;
    if (zoomScale <= 1.001) {
      zoomScale = 1;
      panX = 0;
      panY = 0;
      return;
    }
    // Clamp strictly so the viewport stays filled by the zoomed stage (never pans off to black void)
    const minX = w - w * zoomScale;
    const minY = h - h * zoomScale;
    panX = Math.max(minX, Math.min(0, panX));
    panY = Math.max(minY, Math.min(0, panY));
  }

  function applyZoomTransform() {
    clampPan();
    const zoomed = zoomScale > 1.001;
    if (stage) {
      stage.style.transform = zoomed ? `translate3d(${panX.toFixed(1)}px, ${panY.toFixed(1)}px, 0) scale(${zoomScale.toFixed(3)})` : "";
      stage.classList.toggle("zoomed", zoomed);
      stage.classList.toggle("panning", zoomed && isPanning);
    }
    document.body.classList.toggle("zoomed", zoomed);
    if (zoomBadge && zoomed) {
      zoomBadge.textContent = `${zoomScale.toFixed(1)}×`;
    }
  }

  function resetZoom() {
    zoomScale = 1;
    panX = 0;
    panY = 0;
    isPanning = false;
    applyZoomTransform();
  }

  if (zoomBadge) {
    zoomBadge.onclick = (e) => {
      e.stopPropagation();
      resetZoom();
    };
  }

  document.addEventListener("wheel", (e) => {
    if (e.target && e.target.closest && e.target.closest("#hud, #clipMenu")) return;
    if (roomClosed) return;
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.18 : (1 / 1.18);
    const next = Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, zoomScale * factor));
    const snapped = next < 1.03 ? 1 : next;
    if (Math.abs(snapped - zoomScale) < 0.001) return;
    // Keep the exact pixel under the cursor stationary while zooming
    const mx = e.clientX;
    const my = e.clientY;
    const worldX = (mx - panX) / zoomScale;
    const worldY = (my - panY) / zoomScale;
    zoomScale = snapped;
    panX = mx - worldX * zoomScale;
    panY = my - worldY * zoomScale;
    applyZoomTransform();
  }, { passive: false });

  if (stage) {
    stage.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || zoomScale <= 1.001) return;
      isPanning = true;
      panMoved = false;
      panPointerId = e.pointerId;
      panStartX = e.clientX;
      panStartY = e.clientY;
      panOriginX = panX;
      panOriginY = panY;
      try { stage.setPointerCapture(e.pointerId); } catch {}
      stage.classList.add("panning");
    });
    stage.addEventListener("pointermove", (e) => {
      if (!isPanning || e.pointerId !== panPointerId) return;
      const dx = e.clientX - panStartX;
      const dy = e.clientY - panStartY;
      if (!panMoved && Math.hypot(dx, dy) > 4) panMoved = true;
      panX = panOriginX + dx;
      panY = panOriginY + dy;
      applyZoomTransform();
    });
    const endPan = (e) => {
      if (!isPanning || (panPointerId !== null && e.pointerId !== panPointerId)) return;
      if (panMoved) suppressClickOnce = true;
      isPanning = false;
      panPointerId = null;
      stage.classList.remove("panning");
      try { stage.releasePointerCapture(e.pointerId); } catch {}
    };
    stage.addEventListener("pointerup", endPan);
    stage.addEventListener("pointercancel", endPan);
    stage.addEventListener("dblclick", (e) => {
      if (zoomScale > 1.001) {
        e.stopPropagation();
        resetZoom();
      }
    });
  }

  window.addEventListener("resize", () => {
    if (zoomScale > 1.001) applyZoomTransform();
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "0" && zoomScale > 1.001 && !(e.target && (e.target.tagName === "INPUT" || e.target.tagName === "TEXTAREA"))) {
      resetZoom();
    }
  });

  function cleanupSessionResources() {
    cleanupRescuePc();
    if (statsTimer) { clearInterval(statsTimer); statsTimer = null; }
    if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
    if (wsReconnectTimer) { clearTimeout(wsReconnectTimer); wsReconnectTimer = null; }
    stopWebmRecorder();
    resetClipDiskState();
    if (decoder) { try { if (decoder.state !== "closed") decoder.close(); } catch {} decoder = null; }
    if (relayOpusDec) { try { if (relayOpusDec.state !== "closed") relayOpusDec.close(); } catch {} relayOpusDec = null; }
    if (relayAudioCtx) { try { relayAudioCtx.close(); } catch {} relayAudioCtx = null; relayAudioDest = null; }
    if (relayOutStream) {
      try { relayOutStream.getTracks().forEach(t => t.stop()); } catch {}
      relayOutStream = null;
    }
    if (pc) { try { pc.close(); } catch {} pc = null; }
    for (const cpc of childPcs.values()) { try { cpc.close(); } catch {} }
    childPcs.clear();
    if (ws && (ws.readyState === 0 || ws.readyState === 1)) {
      try { ws.close(); } catch {}
    }
  }

  const onPageUnload = () => {
    roomClosed = true;
    cleanupSessionResources();
  };
  window.addEventListener("beforeunload", onPageUnload);
  window.addEventListener("pagehide", onPageUnload);

  hudBtn.onclick = (e) => {
    e.stopPropagation();
    const open = hud.classList.toggle("open");
    document.body.classList.toggle("hud-open", open);
  };
  document.addEventListener("click", (e) => {
    if (suppressClickOnce) {
      suppressClickOnce = false;
      return;
    }
    if (e.target && e.target.closest && (e.target.closest("#hud") || e.target.closest("#hudBtn") || e.target.closest("#clipBtn") || e.target.closest("#clipMenu") || e.target.closest("#zoomBadge"))) return;
    if (clipMenu && clipMenu.classList.contains("open")) {
      clipMenu.classList.remove("open");
      document.body.classList.remove("clip-menu-open");
      return;
    }
    if (video.muted && video.srcObject) {
      video.muted = false;
      video.play().catch(() => {});
    }
    if (relayAudioCtx && relayAudioCtx.state === "suspended") {
      relayAudioCtx.resume().catch(() => {});
    }
    try {
      if (window.parent && window.parent !== window) {
        window.parent.postMessage({ type: "sse-toggle-expand" }, "*");
      }
    } catch {}
  });

  function setStatus(text, cls) {
    statusEl.textContent = text;
    dot.className = "dot" + (cls ? " " + cls : "");
    // Show status pill when connecting/error; auto-hide on idle when live
    document.body.classList.toggle("show-status", cls !== "ok");
  }

  function detectVideoCodecs() {
    try {
      const caps = RTCRtpReceiver.getCapabilities("video");
      if (!caps) return ["H264"];
      const list = new Set();
      for (const c of caps.codecs) {
        const m = (c.mimeType || "").toUpperCase();
        if (m.includes("AV1")) list.add("AV1");
        else if (m.includes("H265") || m.includes("HEVC")) list.add("H265");
        else if (m.includes("VP9")) list.add("VP9");
        else if (m.includes("H264")) list.add("H264");
      }
      return Array.from(list);
    } catch { return ["H264"]; }
  }

  let pc = null;
  let hostId = null;
  let ws = null;
  let statsTimer = null;
  let prevBytes = 0;
  let prevFrames = 0;
  let prevTs = 0;
  let remoteStream = null;
  let pendingCandidates = [];
  let lastError = "";
  let hostLabel = "Host • Pantalla";
  let locCands = { host: 0, srflx: 0, relay: 0, mdns: 0 };
  let remCands = { host: 0, srflx: 0, relay: 0 };
  let relayMode = false;
  let relayReason = "";
  let relayWatchdog = null;
  let decoder = null;
  let decoderCodec = "";
  let relayFrames = 0;
  let relayRxPkts = 0;
  let relayRxKf = 0;
  let relayRxAudio = 0;
  let relayAudioCtx = null;
  let relayAudioDest = null;
  let relayAudioNextTime = 0;
  let relayOpusDec = null;
  let relayAudioMode = "none";
  let roomClosed = false;
  let wsRetries = 0;
  let wsReconnectTimer = null;
  let lastSwarmReportTs = 0;
  let relayDecodeErrors = 0;
  let relayBytes = 0;
  let relayPrevFrames = 0;
  let relayPrevBytes = 0;
  let relayPrevTs = 0;
  let relayW = 0;
  let relayH = 0;
  let lastHostDiag = null;
  let lastRelayDiag = null;
  let lastSnapshotText = "";
  let lastDiagReportTs = 0;
  let reportedFirstFrame = false;
  let irohMode = false;
  let irohPathMode = "iroh-direct";
  let irohRttMs = null;
  let irohWs = null;
  const rawIrohWs = qs.get("irohWs") || "";
  const irohWsUrl = /^ws:\/\/127\.0\.0\.1:\d+\/api\/iroh\/watch\/ws\?/i.test(rawIrohWs) ? rawIrohWs : "";
  let streamReadySent = false;
  let swarmParentId = null;
  let swarmDepth = 0;
  let hasPublicSrflx = false;
  let hasGlobalIpv6 = false;
  let waitingBridgeDecision = false;
  let bridgeDecisionTimer = null;
  let rescuePc = null;
  let rescueBridgeId = null;
  let rescuePendingCands = [];
  let rescueStream = null;
  let rescueCheckTimer = null;
  const childPcs = new Map();
  let relayOutStream = null;
  let ICE_CFG = {
    iceServers: [
      { urls: "stun:stun.l.google.com:19302" },
      { urls: "stun:stun1.l.google.com:19302" },
      { urls: "stun:stun.cloudflare.com:3478" }
    ],
    iceTransportPolicy: "all"
  };

  function markStreamReadyOnce() {
    if (streamReadySent || !ws || ws.readyState !== 1) return;
    streamReadySent = true;
    ws.send(JSON.stringify({ type: "stream-ready" }));
  }

  function getOutgoingStream() {
    if (relayMode) {
      if (!relayOutStream && typeof canvas.captureStream === "function") {
        try {
          relayOutStream = canvas.captureStream(60);
          if (relayAudioDest && relayAudioDest.stream) {
            for (const at of relayAudioDest.stream.getAudioTracks()) {
              relayOutStream.addTrack(at);
            }
          }
        } catch {}
      }
      return relayOutStream;
    }
    return remoteStream;
  }

  async function addSwarmChild(childId) {
    const outStream = getOutgoingStream();
    if (!outStream || !outStream.getVideoTracks().length || !ws || ws.readyState !== 1) return;
    const old = childPcs.get(childId);
    if (old) { try { old.close(); } catch {} childPcs.delete(childId); }
    const cpc = new RTCPeerConnection(ICE_CFG);
    childPcs.set(childId, cpc);
    for (const track of outStream.getTracks()) cpc.addTrack(track, outStream);
    cpc.onicecandidate = (ev) => {
      if (ev.candidate && ws && ws.readyState === 1) {
        ws.send(JSON.stringify({ type: "swarm-ice", to: childId, candidate: ev.candidate }));
      }
    };
    cpc.onconnectionstatechange = () => {
      if (cpc.connectionState === "failed" || cpc.connectionState === "closed") {
        childPcs.delete(childId);
        try { cpc.close(); } catch {}
      }
    };
    try {
      const offer = await cpc.createOffer();
      await cpc.setLocalDescription(offer);
      ws.send(JSON.stringify({ type: "swarm-offer", to: childId, sdp: cpc.localDescription }));
    } catch {}
  }

  function closeSwarmChild(childId) {
    const cpc = childPcs.get(childId);
    if (cpc) {
      childPcs.delete(childId);
      try { cpc.close(); } catch {}
    }
  }

  function findSpsCodec(u8) {
    for (let i = 0; i + 7 < u8.length; i++) {
      let sc = 0;
      if (u8[i] === 0 && u8[i+1] === 0 && u8[i+2] === 1) sc = 3;
      else if (u8[i] === 0 && u8[i+1] === 0 && u8[i+2] === 0 && u8[i+3] === 1) sc = 4;
      if (sc > 0 && (u8[i + sc] & 0x1F) === 7 && i + sc + 3 < u8.length) {
        const hx = b => b.toString(16).padStart(2, "0");
        return `avc1.${hx(u8[i+sc+1])}${hx(u8[i+sc+2])}${hx(u8[i+sc+3])}`;
      }
    }
    return "avc1.4d0032";
  }

  function cleanupRescuePc() {
    if (rescueCheckTimer) { clearInterval(rescueCheckTimer); rescueCheckTimer = null; }
    if (bridgeDecisionTimer) { clearTimeout(bridgeDecisionTimer); bridgeDecisionTimer = null; }
    waitingBridgeDecision = false;
    rescuePendingCands = [];
    rescueBridgeId = null;
    rescueStream = null;
    if (rescuePc) { try { rescuePc.close(); } catch {} rescuePc = null; }
  }

  function detectLocalNatTier() {
    if (relayMode) return 2;
    if (hasPublicSrflx || hasGlobalIpv6) return 0;
    if (pc && (pc.iceConnectionState === "connected" || pc.iceConnectionState === "completed")) return 1;
    return 2;
  }

  function inspectCandidateForNat(str) {
    if (!str) return;
    // Extract IP from SDP candidate line: candidate:<f> <c> <proto> <prio> <ip> <port> typ <type>
    const m = str.match(/candidate:\S+\s+\d+\s+\S+\s+\d+\s+(\S+)\s+\d+\s+typ\s+(\S+)/i);
    if (!m) return;
    const ip = m[1];
    const typ = m[2].toLowerCase();
    if (ip.includes(":")) {
      const low = ip.toLowerCase();
      const isPrivateV6 = low.startsWith("fe80:") || low.startsWith("fc") || low.startsWith("fd") || low.startsWith("2001:0:") || low.startsWith("2001:0000:") || low.startsWith("2002:") || low === "::1";
      if (!isPrivateV6 && !ip.includes(".")) hasGlobalIpv6 = true;
    } else if (typ === "srflx") {
      const parts = ip.split(".").map(Number);
      if (parts.length === 4 && parts.every(n => Number.isFinite(n))) {
        const [a, b] = parts;
        const isPriv = a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 169 && b === 254) || (a === 100 && b >= 64 && b <= 127);
        if (!isPriv) hasPublicSrflx = true;
      }
    }
  }

  function requestBridgeOrRelay(reason) {
    if (relayMode || waitingBridgeDecision || strictP2p) return;
    if (!swarmParentId && ws && ws.readyState === 1) {
      waitingBridgeDecision = true;
      setStatus(`${hostLabel} • Buscando puente P2P…`);
      ws.send(JSON.stringify({ type: "direct-failed", reason: reason || "auto" }));
      if (bridgeDecisionTimer) clearTimeout(bridgeDecisionTimer);
      bridgeDecisionTimer = setTimeout(() => {
        if (waitingBridgeDecision && !relayMode) {
          waitingBridgeDecision = false;
          activateRelayFallback(reason || "no-bridge-timeout");
        }
      }, 6500);
      return;
    }
    activateRelayFallback(reason);
  }

  async function startBackgroundRescueFromBridge(bridgeId, sdp) {
    cleanupRescuePc();
    rescueBridgeId = bridgeId;
    rescueStream = new MediaStream();
    const rpc = new RTCPeerConnection(ICE_CFG);
    rescuePc = rpc;
    rpc.ontrack = ev => {
      if (ev.track && !rescueStream.getTracks().some(t => t.id === ev.track.id)) {
        rescueStream.addTrack(ev.track);
      }
    };
    rpc.onicecandidate = ev => {
      if (ev.candidate && ws && ws.readyState === 1) {
        ws.send(JSON.stringify({ type: "swarm-ice", to: bridgeId, candidate: ev.candidate }));
      }
    };
    rpc.oniceconnectionstatechange = () => {
      if (rpc.iceConnectionState === "failed" || rpc.iceConnectionState === "closed") {
        if (rescuePc === rpc) cleanupRescuePc();
      }
    };
    try {
      await rpc.setRemoteDescription(sdp);
      for (const c of rescuePendingCands.splice(0)) await rpc.addIceCandidate(c).catch(() => {});
      const ans = await rpc.createAnswer();
      await rpc.setLocalDescription(ans);
      if (ws && ws.readyState === 1) {
        ws.send(JSON.stringify({ type: "swarm-answer", to: bridgeId, sdp: rpc.localDescription }));
      }
      const startedAt = Date.now();
      rescueCheckTimer = setInterval(async () => {
        if (rescuePc !== rpc) return;
        if (Date.now() - startedAt > 9000) {
          cleanupRescuePc();
          return;
        }
        try {
          const rep = await rpc.getStats();
          let okFrames = 0;
          rep.forEach(s => { if (s.type === "inbound-rtp" && s.kind === "video") okFrames = s.framesDecoded || 0; });
          if (okFrames > 0 || (rpc.iceConnectionState === "connected" && rescueStream.getVideoTracks().length > 0)) {
            // Seamless zero-cut promotion from Relay -> Swarm bridge!
            clearInterval(rescueCheckTimer);
            rescueCheckTimer = null;
            const promotedBridge = bridgeId;
            const promotedStream = rescueStream;
            rescuePc = null;
            rescueBridgeId = null;
            rescueStream = null;
            relayMode = false;
            swarmParentId = promotedBridge;
            pc = rpc;
            remoteStream = promotedStream;
            video.srcObject = remoteStream;
            video.style.display = "block";
            canvas.style.display = "none";
            video.play().catch(() => { video.muted = true; video.play().catch(() => {}); });
            if (decoder) { try { if (decoder.state !== "closed") decoder.close(); } catch {} decoder = null; }
            if (relayOpusDec) { try { if (relayOpusDec.state !== "closed") relayOpusDec.close(); } catch {} relayOpusDec = null; }
            if (relayAudioCtx) { try { relayAudioCtx.close(); } catch {} relayAudioCtx = null; relayAudioDest = null; }
            if (ws && ws.readyState === 1) {
              ws.send(JSON.stringify({ type: "relay-stop", bridgeId: promotedBridge }));
            }
            setStatus(`${hostLabel} • En vivo (Puente P2P)`, "ok");
            markStreamReadyOnce();
            maybeStartClipRecorder();
          }
        } catch {}
      }, 450);
    } catch {
      if (rescuePc === rpc) cleanupRescuePc();
    }
  }

  function activateRelayFallback(reason) {
    if (relayMode) return;
    if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
    if (bridgeDecisionTimer) { clearTimeout(bridgeDecisionTimer); bridgeDecisionTimer = null; }
    waitingBridgeDecision = false;
    if (!("VideoDecoder" in window)) {
      lastError = "WebCodecs (VideoDecoder) no soportado en este navegador.";
      setStatus("Sin WebCodecs para Relay", "err");
      return;
    }
    relayMode = true;
    relayReason = reason || "auto";
    stopWebmRecorder();
    resetClipDiskState();
    if (pc) { try { pc.close(); } catch {} pc = null; }
    video.style.display = "none";
    canvas.style.display = "block";
    setStatus(`${hostLabel} • Conectando Relay…`);
    if (ws && ws.readyState === 1) {
      const audioCodec = ("AudioDecoder" in window) ? "opus" : "pcm16";
      ws.send(JSON.stringify({ type: "relay-start", reason: relayReason, audioCodec }));
    }
  }

  function ensureRelayAudioCtx(sampleRate) {
    if (!relayAudioCtx) {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return null;
      relayAudioCtx = new AC({ sampleRate: sampleRate || 48000 });
      relayAudioDest = relayAudioCtx.createMediaStreamDestination();
      relayAudioNextTime = relayAudioCtx.currentTime + 0.06;
    }
    if (relayAudioCtx.state === "suspended") {
      relayAudioCtx.resume().catch(() => {});
    }
    return relayAudioCtx;
  }

  function scheduleAudioBuffer(ab) {
    if (!relayAudioCtx) return;
    const src = relayAudioCtx.createBufferSource();
    src.buffer = ab;
    src.connect(relayAudioCtx.destination);
    if (relayAudioDest) src.connect(relayAudioDest);
    const now = relayAudioCtx.currentTime;
    if (relayAudioNextTime < now || relayAudioNextTime > now + 0.25) {
      relayAudioNextTime = now + 0.05;
    }
    src.start(relayAudioNextTime);
    relayAudioNextTime += ab.duration;
  }

  function handleRelayOpusAudio(buf) {
    const view = new DataView(buf);
    if (buf.byteLength < 16) return;
    const sampleRate = view.getUint32(1, true) || 48000;
    const channels = Math.max(1, Math.min(2, view.getUint16(5, true) || 2));
    const ptsUs = Number(view.getBigUint64(7, true));
    const payload = new Uint8Array(buf, 15);
    relayAudioMode = "opus-128k";
    relayRxAudio++;
    recordRelayPacketForClip(1, true, ptsUs, payload);
    const actx = ensureRelayAudioCtx(sampleRate);
    if (!actx || !("AudioDecoder" in window)) return;
    if (!relayOpusDec || relayOpusDec.state === "closed") {
      relayOpusDec = new AudioDecoder({
        output: ad => {
          try {
            const chs = ad.numberOfChannels || channels;
            const frames = ad.numberOfFrames;
            const ab = actx.createBuffer(chs, frames, ad.sampleRate || sampleRate);
            for (let ch = 0; ch < chs; ch++) {
              const out = ab.getChannelData(ch);
              ad.copyTo(out, { planeIndex: ch, format: "f32-planar" });
            }
            scheduleAudioBuffer(ab);
          } catch {}
          ad.close();
        },
        error: () => {
          try { if (relayOpusDec && relayOpusDec.state !== "closed") relayOpusDec.close(); } catch {}
          relayOpusDec = null;
        }
      });
      try {
        relayOpusDec.configure({ codec: "opus", sampleRate, numberOfChannels: channels });
      } catch {
        relayOpusDec = null;
        return;
      }
    }
    try {
      relayOpusDec.decode(new EncodedAudioChunk({ type: "key", timestamp: ptsUs, data: payload }));
    } catch {}
  }

  function handleRelayPcm16Audio(buf) {
    const view = new DataView(buf);
    if (buf.byteLength < 11) return;
    const sampleRate = view.getUint32(1, true) || 48000;
    const channels = Math.max(1, Math.min(2, view.getUint16(5, true) || 2));
    const pcmBytes = buf.slice(7);
    const frameCount = Math.floor(pcmBytes.byteLength / (2 * channels));
    if (frameCount <= 0) return;
    relayAudioMode = "pcm16";
    relayRxAudio++;
    try {
      const actx = ensureRelayAudioCtx(sampleRate);
      if (!actx) return;
      const samples = new Int16Array(pcmBytes);
      const ab = actx.createBuffer(channels, frameCount, sampleRate);
      for (let ch = 0; ch < channels; ch++) {
        const out = ab.getChannelData(ch);
        for (let i = 0; i < frameCount; i++) out[i] = (samples[i * channels + ch] || 0) / 32768.0;
      }
      scheduleAudioBuffer(ab);
    } catch {}
  }

  function handleRelayAudio(buf) {
    const view = new DataView(buf);
    if (buf.byteLength < 15) return;
    const sampleRate = view.getUint32(1, true) || 48000;
    const channels = Math.max(1, Math.min(2, view.getUint16(5, true) || 2));
    const pcmBytes = buf.slice(7);
    const frameCount = Math.floor(pcmBytes.byteLength / (4 * channels));
    if (frameCount <= 0) return;
    relayAudioMode = "pcm-f32";
    relayRxAudio++;
    try {
      const actx = ensureRelayAudioCtx(sampleRate);
      if (!actx) return;
      const samples = new Float32Array(pcmBytes);
      const ab = actx.createBuffer(channels, frameCount, sampleRate);
      for (let ch = 0; ch < channels; ch++) {
        const out = ab.getChannelData(ch);
        for (let i = 0; i < frameCount; i++) out[i] = samples[i * channels + ch] || 0;
      }
      scheduleAudioBuffer(ab);
    } catch {}
  }

  function handleRelayBinary(buf) {
    if (!relayMode) return;
    const u8 = new Uint8Array(buf);
    if (u8.byteLength < 10) return;
    if (u8[0] === 0x03) {
      handleRelayOpusAudio(buf);
      return;
    }
    if (u8[0] === 0x04) {
      handleRelayPcm16Audio(buf);
      return;
    }
    if (u8[0] === 0x02) {
      handleRelayAudio(buf);
      return;
    }
    const isKey = (u8[0] & 1) === 1;
    const view = new DataView(buf);
    const ptsUs = Number(view.getBigUint64(1, true));
    const payload = u8.subarray(9);
    relayBytes += u8.byteLength;
    relayRxPkts++;
    if (isKey) relayRxKf++;
    recordRelayPacketForClip(0, isKey, ptsUs, payload);

    if (!decoder || decoder.state === "closed") {
      if (!isKey) return;
      decoderCodec = findSpsCodec(payload);
      decoder = new VideoDecoder({
        output: frame => {
          relayW = frame.displayWidth || frame.codedWidth || relayW;
          relayH = frame.displayHeight || frame.codedHeight || relayH;
          if (canvas.width !== relayW || canvas.height !== relayH) {
            canvas.width = relayW;
            canvas.height = relayH;
          }
          if (ctx) ctx.drawImage(frame, 0, 0, relayW, relayH);
          frame.close();
          relayFrames++;
          if (relayFrames === 1) {
            setStatus(
              irohMode
                ? `${hostLabel} • En vivo (${irohPathMode === "iroh-direct" ? "iroh P2P" : "iroh Relay"})`
                : `${hostLabel} • En vivo (Relay)`,
              "ok"
            );
            markStreamReadyOnce();
          }
        },
        error: err => {
          relayDecodeErrors++;
          lastError = `VideoDecoder: ${String(err && err.message || err)}`;
          try { if (decoder && decoder.state !== "closed") decoder.close(); } catch {}
          decoder = null;
        }
      });
      try {
        decoder.configure({ codec: decoderCodec, optimizeForLatency: true, hardwareAcceleration: "prefer-hardware" });
      } catch (e) {
        try {
          decoder.configure({ codec: decoderCodec, optimizeForLatency: true });
        } catch (e2) {
          relayDecodeErrors++;
          lastError = `configure(${decoderCodec}): ${String(e2 && e2.message || e2)}`;
          return;
        }
      }
    }
    try {
      decoder.decode(new EncodedVideoChunk({
        type: isKey ? "key" : "delta",
        timestamp: ptsUs,
        data: payload
      }));
    } catch (e) {
      relayDecodeErrors++;
      lastError = `decode: ${String(e && e.message || e)}`;
    }
  }

  function sendViewerDiag(diagObj, force) {
    const now = Date.now();
    const isStuck = relayMode ? relayFrames === 0 : prevFrames === 0;
    const minInterval = isStuck ? 3000 : 15000;
    if (!force && now - lastDiagReportTs < minInterval) return;
    lastDiagReportTs = now;
    try {
      if (ws && ws.readyState === 1) {
        ws.send(JSON.stringify({ type: "viewer-diag", diag: diagObj }));
      }
    } catch {}
    try {
      if (window.parent && window.parent !== window) {
        window.parent.postMessage({ type: "sse-viewer-diag", host: hostLabel, diag: diagObj }, "*");
      }
    } catch {}
  }

  const copyDiagBtn = document.getElementById("sseCopyDiag");
  if (copyDiagBtn) {
    copyDiagBtn.onclick = (e) => {
      e.stopPropagation();
      navigator.clipboard?.writeText(lastSnapshotText).then(() => {
        copyDiagBtn.textContent = "Diagnóstico copiado";
        setTimeout(() => { copyDiagBtn.textContent = "Copiar diagnóstico"; }, 1800);
      }).catch(() => {});
    };
  }

  function countCand(bucket, str) {
    if (!str) return;
    if (/\.local\b/i.test(str) && "mdns" in bucket) bucket.mdns++;
    if (/\btyp srflx\b/i.test(str)) bucket.srflx++;
    else if (/\btyp relay\b/i.test(str)) bucket.relay++;
    else if (/\btyp host\b/i.test(str)) bucket.host++;
  }

  function makePc() {
    if (pc) { try { pc.close(); } catch {} }
    pendingCandidates = [];
    locCands = { host: 0, srflx: 0, relay: 0, mdns: 0 };
    remCands = { host: 0, srflx: 0, relay: 0 };
    remoteStream = new MediaStream();
    video.srcObject = remoteStream;
    pc = new RTCPeerConnection(ICE_CFG);
    pc.ontrack = (ev) => {
      try {
        const track = ev.track;
        if (track && !remoteStream.getTracks().some(t => t.id === track.id)) remoteStream.addTrack(track);
        if (video.srcObject !== remoteStream) video.srcObject = remoteStream;
        if (track && track.kind === "video") {
          track.onunmute = () => {
            video.play().catch(() => { video.muted = true; video.play().catch(() => {}); });
          };
        }
        const p = video.play();
        if (p && typeof p.catch === "function") {
          p.catch(() => { video.muted = true; video.play().catch(() => {}); });
        }
      } catch (e) {
        lastError = String(e && e.message || e);
      }
    };
    pc.onicecandidate = (ev) => {
      if (ev.candidate && ws && ws.readyState === 1) {
        const cStr = ev.candidate.candidate || "";
        countCand(locCands, cStr);
        inspectCandidateForNat(cStr);
        if (swarmParentId) ws.send(JSON.stringify({ type: "swarm-ice", to: swarmParentId, candidate: ev.candidate }));
        else if (hostId) ws.send(JSON.stringify({ type: "ice-candidate", to: hostId, candidate: ev.candidate }));
      }
    };
    pc.oniceconnectionstatechange = () => {
      if (relayMode) return;
      const ist = pc.iceConnectionState;
      if (ist === "connected" || ist === "completed") {
        if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
        if (bridgeDecisionTimer) { clearTimeout(bridgeDecisionTimer); bridgeDecisionTimer = null; }
        waitingBridgeDecision = false;
        setStatus(swarmParentId ? `${hostLabel} • En vivo (Puente P2P)` : `${hostLabel} • En vivo`, "ok");
        markStreamReadyOnce();
        maybeStartClipRecorder();
      } else if (ist === "checking") {
        setStatus(`${hostLabel} • Conectando P2P…`);
      } else if (ist === "failed") {
        if (!strictP2p) requestBridgeOrRelay("ice-failed");
        else setStatus(`${hostLabel} • P2P falló`, "err");
      } else if (ist === "disconnected") {
        setStatus(`${hostLabel} • Reconectando P2P…`, "err");
      }
    };
    pc.onconnectionstatechange = () => {
      if (relayMode) return;
      const st = pc.connectionState;
      if (st === "connected") {
        if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
        if (bridgeDecisionTimer) { clearTimeout(bridgeDecisionTimer); bridgeDecisionTimer = null; }
        waitingBridgeDecision = false;
        setStatus(swarmParentId ? `${hostLabel} • En vivo (Puente P2P)` : `${hostLabel} • En vivo`, "ok");
        markStreamReadyOnce();
        maybeStartClipRecorder();
      } else if (st === "failed" && !strictP2p) {
        requestBridgeOrRelay("conn-failed");
      }
    };
    return pc;
  }

  function startStats() {
    if (statsTimer) clearInterval(statsTimer);
    statsTimer = setInterval(async () => {
      if (relayMode) {
        const now = performance.now();
        let fps = "—", mbps = "0.0";
        if (relayPrevTs && now > relayPrevTs) {
          const dt = (now - relayPrevTs) / 1000;
          if (dt > 0) {
            fps = Math.round((relayFrames - relayPrevFrames) / dt);
            mbps = (((relayBytes - relayPrevBytes) * 8) / (dt * 1e6)).toFixed(2);
          }
        }
        relayPrevFrames = relayFrames;
        relayPrevBytes = relayBytes;
        relayPrevTs = now;
        const h = lastHostDiag || {};
        const r = lastRelayDiag || {};
        const diagObj = {
          mode: "relay-wss-webcodecs",
          relayReason,
          host: h,
          serverRelay: r,
          viewer: {
            rxPkts: relayRxPkts,
            rxKf: relayRxKf,
            rxBytes: relayBytes,
            decFrames: relayFrames,
            decErrors: relayDecodeErrors,
            decoderState: decoder ? decoder.state : "null",
            decoderCodec,
            res: relayW ? `${relayW}x${relayH}` : null,
            fps,
            mbps,
            lastError,
            userAgent: navigator.userAgent
          },
          iceLoc: locCands,
          iceRem: remCands
        };
        lastSnapshotText = JSON.stringify(diagObj, null, 2);
        const firstLive = relayFrames > 0 && !reportedFirstFrame;
        if (firstLive) reportedFirstFrame = true;
        sendViewerDiag(diagObj, firstLive || relayDecodeErrors > 0);
        hudBody.innerHTML =
          `<div><span class="muted">Modo:</span> Relay HTTPS (${relayReason || "auto"}) • audio ${relayAudioMode}</div>` +
          `<div><span class="muted">Host GPU:</span> ${h.adapter || "?"} (${h.encoder || "?"} ${h.hardware ? "HW" : "SW"})</div>` +
          `<div><span class="muted">Host enc:</span> ${h.encodedFps ?? "?"} fps • ${h.packetsSent ?? "?"} pkts • ${h.keyframes ?? "?"} kf</div>` +
          (h.lastError ? `<div class="err"><span class="muted">Host err:</span> ${h.lastError}</div>` : "") +
          `<div><span class="muted">Srv relay:</span> ${r.sentPkts ?? "?"} pkts / ${r.sentKf ?? "?"} kf / a:${r.sentAudio ?? 0} / drop:${r.dropped ?? 0}</div>` +
          `<div><span class="muted">Viewer RX:</span> ${relayRxPkts} pkts / ${relayRxKf} kf • ${mbps} Mbps</div>` +
          `<div><span class="muted">Decoder:</span> ${decoder ? decoder.state : "idle"} (${decoderCodec || "—"}) • ${relayW ? `${relayW}×${relayH}` : "—"} @ ${fps} fps</div>` +
          `<div><span class="muted">Frames dec.:</span> ${relayFrames} (err:${relayDecodeErrors})</div>` +
          `<div><span class="muted">ICE loc/rem:</span> h:${locCands.host} s:${locCands.srflx} / h:${remCands.host} s:${remCands.srflx}</div>` +
          formatClipHudLine() +
          (lastError ? `<div class="err"><span class="muted">Error:</span> ${lastError}</div>` : "") +
          (relayRxPkts === 0 && (h.packetsSent === 0) ? `<div class="warn">Host envía 0 frames (posible bloqueo de captura WGC o fullscreen exclusivo).</div>` : "");
        return;
      }
      if (!pc) return;
      try {
        const rep = await pc.getStats();
        let res = "—", fps = "—", codec = "—", loss = 0, rtt = "—", mode = "P2P", mbps = "0.0", framesDec = 0;
        const codecs = {};
        rep.forEach(s => { if (s.type === "codec") codecs[s.id] = (s.mimeType || "").split("/")[1] || "?"; });
        rep.forEach(s => {
          if (s.type === "inbound-rtp" && s.kind === "video") {
            if (s.frameWidth) res = `${s.frameWidth}×${s.frameHeight}`;
            if (s.codecId && codecs[s.codecId]) codec = codecs[s.codecId];
            loss = s.packetsLost || 0;
            framesDec = s.framesDecoded || 0;
            if (prevTs && s.timestamp > prevTs) {
              const dt = (s.timestamp - prevTs) / 1000;
              if (dt > 0) {
                if (s.bytesReceived != null) mbps = (((s.bytesReceived - prevBytes) * 8) / (dt * 1e6)).toFixed(2);
                if (s.framesDecoded != null && prevFrames > 0) fps = Math.round((s.framesDecoded - prevFrames) / dt);
              }
            }
            if (fps === "—" && s.framesPerSecond != null) fps = Math.round(s.framesPerSecond);
            prevBytes = s.bytesReceived || 0;
            prevFrames = s.framesDecoded || 0;
            prevTs = s.timestamp || 0;
          }
          if (s.type === "candidate-pair" && s.state === "succeeded" && s.nominated) {
            if (s.currentRoundTripTime != null) rtt = `${Math.round(s.currentRoundTripTime * 1000)} ms`;
            const loc = rep.get(s.localCandidateId);
            const rem = rep.get(s.remoteCandidateId);
            if ((loc && loc.candidateType === "relay") || (rem && rem.candidateType === "relay")) mode = "Relay TURN";
          }
        });
        const vTracks = remoteStream ? remoteStream.getVideoTracks().length : 0;
        const aTracks = remoteStream ? remoteStream.getAudioTracks().length : 0;
        const p2pDiag = {
          mode: swarmParentId ? `swarm-d${swarmDepth}` : mode,
          connState: pc.connectionState,
          iceState: pc.iceConnectionState,
          iceLoc: locCands,
          iceRem: remCands,
          res, fps, codec, mbps, framesDec, rtt, loss, lastError
        };
        lastSnapshotText = JSON.stringify(p2pDiag, null, 2);
        const firstP2pLive = framesDec > 0 && !reportedFirstFrame;
        if (firstP2pLive) reportedFirstFrame = true;
        sendViewerDiag(p2pDiag, firstP2pLive || pc.iceConnectionState === "failed");
        let rttMsVal = null;
        rep.forEach(s => {
          if (s.type === "candidate-pair" && s.state === "succeeded" && s.nominated && s.currentRoundTripTime != null) {
            rttMsVal = s.currentRoundTripTime * 1000;
          }
        });
        if (ws && ws.readyState === 1 && streamReadySent && Date.now() - lastSwarmReportTs >= 4000) {
          lastSwarmReportTs = Date.now();
          const lossPct = framesDec > 0 ? Math.min(100, (loss / Math.max(1, framesDec + loss)) * 100) : 0;
          try {
            ws.send(JSON.stringify({
              type: "swarm-stats",
              rttMs: rttMsVal,
              lossPct,
              canRelay: !relayMode,
              natTier: detectLocalNatTier()
            }));
          } catch {}
        }
        hudBody.innerHTML =
          `<div><span class="muted">Estado:</span> ${pc.connectionState} / ICE: ${pc.iceConnectionState}</div>` +
          `<div><span class="muted">Enlace:</span> ${swarmParentId ? `P2P Swarm (nivel ${swarmDepth})` : mode} (V:${vTracks} A:${aTracks})</div>` +
          (childPcs.size > 0 ? `<div><span class="muted">Compartiendo con:</span> ${childPcs.size}</div>` : "") +
          `<div><span class="muted">ICE loc:</span> h:${locCands.host} s:${locCands.srflx} r:${locCands.relay}</div>` +
          `<div><span class="muted">ICE rem:</span> h:${remCands.host} s:${remCands.srflx} r:${remCands.relay}</div>` +
          `<div><span class="muted">Vídeo:</span> ${res} @ ${fps} fps (${codec})</div>` +
          `<div><span class="muted">Frames dec.:</span> ${framesDec} • ${mbps} Mbps</div>` +
          `<div><span class="muted">RTT / Loss:</span> ${rtt} / ${loss} pkts</div>` +
          formatClipHudLine() +
          (lastError ? `<div class="err"><span class="muted">Error:</span> ${lastError}</div>` : "");
      } catch {}
    }, 1000);
  }

  function connect() {
    if (!room || !token) { setStatus("Falta room/token", "err"); return; }
    ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => {
      wsRetries = 0;
      setStatus("Conectando sala…");
      ws.send(JSON.stringify({ type: "codec-caps", codecs: detectVideoCodecs() }));
      startStats();
    };
    ws.onmessage = async (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        handleRelayBinary(ev.data);
        return;
      }
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === "relay-ready") {
          if (msg.host) lastHostDiag = msg.host;
          setStatus(`${hostLabel} • Recibiendo Relay…`);
          return;
        }
        if (msg.type === "relay-diag") {
          if (msg.host) lastHostDiag = msg.host;
          if (msg.relay) lastRelayDiag = msg.relay;
          return;
        }
        if (msg.type === "relay-denied") {
          lastError = `Relay lleno (máx. ${msg.maxRelay ?? 2}). Usa TURN propio o espera a que se libere un hueco.`;
          setStatus("Relay lleno", "err");
          return;
        }
        if (msg.type === "welcome") {
          hostLabel = `${msg.hostName || "Host"} • ${msg.sourceTitle || "Pantalla"}`;
          swarmParentId = msg.parentPeerId || null;
          swarmDepth = msg.swarmDepth || 0;
          if (Array.isArray(msg.iceServers) && msg.iceServers.length > 0) {
            ICE_CFG = {
              iceServers: msg.iceServers,
              iceTransportPolicy: msg.iceTransportPolicy === "relay" ? "relay" : "all"
            };
          }
          if (!msg.swarmDirect && !msg.parentPeerId) {
            setStatus(`${hostLabel} • En cola Swarm…`);
          } else {
            setStatus(swarmParentId ? `${hostLabel} • Conectando Swarm…` : hostLabel);
          }
          const h = (msg.peers || []).find(p => p.role === "host");
          if (h) hostId = h.peerId;
        } else if (msg.type === "bridge-trying" && msg.parentPeerId) {
          waitingBridgeDecision = true;
          swarmParentId = msg.parentPeerId;
          swarmDepth = msg.swarmDepth || 1;
          setStatus(`${hostLabel} • Conectando vía puente P2P…`);
        } else if (msg.type === "no-bridge") {
          if (waitingBridgeDecision && !relayMode) {
            waitingBridgeDecision = false;
            if (bridgeDecisionTimer) { clearTimeout(bridgeDecisionTimer); bridgeDecisionTimer = null; }
            activateRelayFallback("no-bridge");
          }
        } else if (msg.type === "swarm-add-child" && msg.childId) {
          addSwarmChild(msg.childId);
        } else if (msg.type === "swarm-offer" && msg.from && msg.sdp) {
          if (relayMode) {
            // Zero-cut background rescue: keep Relay playing until P2P bridge decodes real frames!
            startBackgroundRescueFromBridge(msg.from, msg.sdp);
            return;
          }
          if (bridgeDecisionTimer) { clearTimeout(bridgeDecisionTimer); bridgeDecisionTimer = null; }
          waitingBridgeDecision = false;
          swarmParentId = msg.from;
          const p = makePc();
          remCands = { host: 0, srflx: 0, relay: 0 };
          if (msg.sdp.sdp) for (const ln of String(msg.sdp.sdp).split(/\r?\n/)) if (ln.startsWith("a=candidate:")) countCand(remCands, ln);
          await p.setRemoteDescription(msg.sdp);
          for (const c of pendingCandidates.splice(0)) await p.addIceCandidate(c).catch(() => {});
          const ans = await p.createAnswer();
          await p.setLocalDescription(ans);
          ws.send(JSON.stringify({ type: "swarm-answer", to: msg.from, sdp: p.localDescription }));
        } else if (msg.type === "swarm-answer" && msg.from && msg.sdp) {
          const cpc = childPcs.get(msg.from);
          if (cpc) await cpc.setRemoteDescription(msg.sdp).catch(() => {});
        } else if (msg.type === "swarm-ice" && msg.from && msg.candidate) {
          const cpc = childPcs.get(msg.from);
          if (cpc && cpc.remoteDescription && cpc.remoteDescription.type) {
            await cpc.addIceCandidate(msg.candidate).catch(() => {});
          } else if (rescuePc && rescueBridgeId === msg.from) {
            if (rescuePc.remoteDescription && rescuePc.remoteDescription.type) await rescuePc.addIceCandidate(msg.candidate).catch(() => {});
            else rescuePendingCands.push(msg.candidate);
          } else if (swarmParentId === msg.from && pc) {
            countCand(remCands, msg.candidate.candidate || "");
            if (pc.remoteDescription && pc.remoteDescription.type) await pc.addIceCandidate(msg.candidate).catch(() => {});
            else pendingCandidates.push(msg.candidate);
          }
        } else if (msg.type === "swarm-parent-left") {
          streamReadySent = false;
          swarmParentId = null;
          if (pc) { try { pc.close(); } catch {} pc = null; }
          if (ws && ws.readyState === 1) ws.send(JSON.stringify({ type: "swarm-reattach" }));
        } else if (msg.type === "swarm-attached") {
          swarmParentId = msg.parentPeerId || null;
          swarmDepth = msg.swarmDepth || 0;
        } else if (msg.type === "peer-left" && msg.peerId) {
          closeSwarmChild(msg.peerId);
        } else if (msg.type === "offer") {
          hostId = msg.from;
          const p = makePc();
          remCands = { host: 0, srflx: 0, relay: 0 };
          if (msg.sdp && msg.sdp.sdp) for (const ln of String(msg.sdp.sdp).split(/\r?\n/)) if (ln.startsWith("a=candidate:")) countCand(remCands, ln);
          await p.setRemoteDescription(msg.sdp);
          for (const c of pendingCandidates.splice(0)) await p.addIceCandidate(c).catch(() => {});
          const ans = await p.createAnswer();
          await p.setLocalDescription(ans);
          ws.send(JSON.stringify({ type: "answer", to: hostId, sdp: p.localDescription }));
          if (relayWatchdog) clearTimeout(relayWatchdog);
          relayWatchdog = setTimeout(() => {
            if (!strictP2p && !relayMode && (!pc || (pc.iceConnectionState !== "connected" && pc.iceConnectionState !== "completed"))) {
              requestBridgeOrRelay("ice-timeout-7s");
            }
          }, 7000);
        } else if (msg.type === "ice-candidate" && pc && msg.candidate) {
          countCand(remCands, msg.candidate.candidate || "");
          if (pc.remoteDescription && pc.remoteDescription.type) await pc.addIceCandidate(msg.candidate).catch(() => {});
          else pendingCandidates.push(msg.candidate);
        } else if (msg.type === "room-closed") {
          roomClosed = true;
          resetZoom();
          cleanupSessionResources();
          setStatus(msg.reason || "Transmisión finalizada", "err");
          try {
            if (window.parent && window.parent !== window) {
              window.parent.postMessage({ type: "sse-stream-ended", host: hostLabel, reason: msg.reason || "closed" }, "*");
            }
          } catch {}
        }
      } catch (e) {
        lastError = String(e && e.message || e);
        setStatus(`Error: ${lastError}`, "err");
      }
    };
    ws.onerror = () => { lastError = "Error WebSocket"; };
    ws.onclose = () => {
      if (statsTimer) { clearInterval(statsTimer); statsTimer = null; }
      if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
      if (roomClosed) {
        setStatus("Desconectado", "err");
        return;
      }
      if (wsRetries < 3) {
        wsRetries++;
        const delayMs = wsRetries * 1200;
        setStatus(`Reconectando señalización (${wsRetries}/3)…`);
        if (wsReconnectTimer) clearTimeout(wsReconnectTimer);
        wsReconnectTimer = setTimeout(() => {
          wsReconnectTimer = null;
          if (!roomClosed) connect();
        }, delayMs);
        return;
      }
      cleanupSessionResources();
      setStatus("Desconectado", "err");
      try {
        if (window.parent && window.parent !== window) {
          window.parent.postMessage({ type: "sse-stream-ended", host: hostLabel, reason: "ws-closed" }, "*");
        }
      } catch {}
    };
  }

  function connectIroh() {
    if (!irohWsUrl) { connect(); return; }
    irohMode = true;
    relayMode = true;
    video.style.display = "none";
    canvas.style.display = "block";
    setStatus("Conectando iroh P2P (QUIC)…");
    let gotAnyFrame = false;
    let fellBack = false;
    const fallbackToWebRtc = (reason) => {
      if (fellBack || roomClosed) return;
      fellBack = true;
      try { if (irohWs) irohWs.close(); } catch {}
      irohWs = null;
      irohMode = false;
      relayMode = false;
      if (statsTimer) { clearInterval(statsTimer); statsTimer = null; }
      canvas.style.display = "none";
      video.style.display = "block";
      setStatus(`Fallback WebRTC (${reason})…`);
      connect();
    };
    try {
      irohWs = new WebSocket(irohWsUrl);
      irohWs.binaryType = "arraybuffer";
    } catch {
      fallbackToWebRtc("ws-init");
      return;
    }
    const startGuard = setTimeout(() => {
      if (!gotAnyFrame && relayFrames === 0 && !fellBack) fallbackToWebRtc("timeout");
    }, 6000);
    irohWs.onopen = () => {
      relayPrevTs = performance.now();
      relayPrevFrames = 0;
      relayPrevBytes = 0;
      if (statsTimer) clearInterval(statsTimer);
      statsTimer = setInterval(() => {
        if (!irohMode || !statsOpen) return;
        const now = performance.now();
        const dt = Math.max(0.1, (now - relayPrevTs) / 1000);
        const fps = Math.round((relayFrames - relayPrevFrames) / dt);
        const mbps = (((relayBytes - relayPrevBytes) * 8) / dt / 1e6).toFixed(2);
        relayPrevFrames = relayFrames;
        relayPrevBytes = relayBytes;
        relayPrevTs = now;
        const rttTxt = irohRttMs != null ? `${Math.round(irohRttMs)} ms` : "–";
        const linkTxt = irohPathMode === "iroh-direct" ? "iroh P2P Directo (QUIC)" : "iroh Relay (QUIC)";
        statsBox.innerHTML =
          `<div><span class="muted">Estado:</span> conectado (${irohPathMode})</div>` +
          `<div><span class="muted">Enlace:</span> ${linkTxt}</div>` +
          `<div><span class="muted">Vídeo:</span> ${relayW || "–"}×${relayH || "–"} @ ${fps} fps (H264)</div>` +
          `<div><span class="muted">Frames dec.:</span> ${relayFrames} • ${mbps} Mbps</div>` +
          `<div><span class="muted">RTT:</span> ${rttTxt} • Audio: ${relayAudioMode}</div>` +
          formatClipHudLine() +
          (lastError ? `<div class="err"><span class="muted">Error:</span> ${lastError}</div>` : "");
      }, 1000);
    };
    irohWs.onmessage = (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        gotAnyFrame = true;
        handleRelayBinary(ev.data);
        return;
      }
      try {
        const msg = JSON.parse(ev.data);
        if (msg.type === "iroh-ready") {
          hostLabel = `${msg.hostName || "Host"} • ${msg.sourceTitle || "Pantalla"}`;
          irohPathMode = msg.mode || "iroh-direct";
          irohRttMs = msg.rttMs != null ? Number(msg.rttMs) : null;
          setStatus(`${hostLabel} • ${irohPathMode === "iroh-direct" ? "iroh P2P" : "iroh Relay"}…`);
        } else if (msg.type === "iroh-path") {
          irohPathMode = msg.mode || irohPathMode;
          irohRttMs = msg.rttMs != null ? Number(msg.rttMs) : irohRttMs;
          if (relayFrames > 0) {
            setStatus(`${hostLabel} • En vivo (${irohPathMode === "iroh-direct" ? "iroh P2P" : "iroh Relay"})`, "ok");
          }
        } else if (msg.type === "iroh-closed") {
          if (relayFrames === 0) {
            fallbackToWebRtc("closed");
          } else {
            cleanupSessionResources();
            setStatus("Desconectado", "err");
            try {
              if (window.parent && window.parent !== window) {
                window.parent.postMessage({ type: "sse-stream-ended", host: hostLabel, reason: "iroh-closed" }, "*");
              }
            } catch {}
          }
        }
      } catch {}
    };
    irohWs.onerror = () => {
      clearTimeout(startGuard);
      if (relayFrames === 0) fallbackToWebRtc("error");
    };
    irohWs.onclose = () => {
      clearTimeout(startGuard);
      if (!fellBack && relayFrames === 0) fallbackToWebRtc("eof");
    };
  }

  if (irohWsUrl) connectIroh();
  else connect();
})();
</script>
</body>
</html>
"##;
