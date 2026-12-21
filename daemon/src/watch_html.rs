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
  video, canvas { width: 100%; height: 100%; object-fit: contain; background: #000; display: block; }
  canvas { display: none; }
  /* Hover-only minimalist top bar: ONLY the clean SVG Stats icon button! */
  .bar { position: fixed; top: 8px; left: 8px; right: 8px; display: flex; align-items: center; justify-content: space-between; pointer-events: none; gap: 8px; opacity: 0; transition: opacity 0.16s ease; z-index: 10; }
  body:hover .bar, body.show-status .bar, body.hud-open .bar { opacity: 1; }
  .pill { pointer-events: none; background: rgba(8, 10, 14, .76); backdrop-filter: blur(10px); -webkit-backdrop-filter: blur(10px); border-radius: 999px; padding: 4px 10px; font-size: 11px; font-weight: 600; display: flex; align-items: center; gap: 7px; color: rgba(242,244,248,.92); max-width: calc(100% - 44px); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: #f59e0b; flex-shrink: 0; }
  .dot.ok { background: #22c55e; }
  .dot.err { background: #ef4444; }
  .icon-btn { pointer-events: auto; width: 28px; height: 28px; border-radius: 7px; background: rgba(8, 10, 14, .74); backdrop-filter: blur(10px); -webkit-backdrop-filter: blur(10px); border: 1px solid rgba(255,255,255,.12); color: #f2f4f8; display: inline-flex; align-items: center; justify-content: center; cursor: pointer; transition: background 0.14s ease, color 0.14s ease, border-color 0.14s ease; flex-shrink: 0; }
  .icon-btn:hover { background: rgba(245, 197, 66, .9); color: #161105; border-color: rgba(245,197,66,.95); }
  body.hud-open .icon-btn { background: rgba(245, 197, 66, .2); color: #ffe08a; border-color: rgba(245,197,66,.55); }
  .hud { position: fixed; bottom: 8px; left: 8px; right: 8px; max-width: 340px; max-height: calc(100vh - 52px); overflow: auto; background: rgba(8, 10, 15, .90); backdrop-filter: blur(14px); -webkit-backdrop-filter: blur(14px); border: 1px solid rgba(255,255,255,.10); border-radius: 10px; padding: 9px 11px; font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: 10.5px; line-height: 1.55; display: none; z-index: 12; user-select: text; }
  .hud.open { display: block; }
  .muted { color: #94a3b8; }
  .warn { color: #fbbf24; }
  .err { color: #f87171; }
  .ok { color: #4ade80; }
  .copy-btn { margin-top: 6px; padding: 4px 8px; border-radius: 6px; border: 1px solid rgba(245,197,66,.4); background: rgba(245,197,66,.12); color: #ffe08a; font-family: system-ui, sans-serif; font-size: 10.5px; font-weight: 600; cursor: pointer; }
  .copy-btn:hover { background: rgba(245,197,66,.85); color: #161105; }
</style>
</head>
<body class="show-status">
  <video id="v" autoplay playsinline></video>
  <canvas id="c"></canvas>
  <div class="bar">
    <div class="pill"><span id="dot" class="dot"></span><span id="status">Conectando…</span></div>
    <button id="hudBtn" class="icon-btn" title="Estadísticas y diagnóstico" aria-label="Estadísticas">
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round">
        <line x1="6" y1="20" x2="6" y2="14"></line>
        <line x1="12" y1="20" x2="12" y2="6"></line>
        <line x1="18" y1="20" x2="18" y2="10"></line>
      </svg>
    </button>
  </div>
  <div id="hud" class="hud"></div>
<script>
(() => {
  const qs = new URLSearchParams(location.search);
  const room = qs.get("room") || "";
  const token = qs.get("token") || "";
  const name = qs.get("name") || "Espectador";
  const strictP2p = qs.get("mode") === "p2p";
  const video = document.getElementById("v");
  const canvas = document.getElementById("c");
  const ctx = canvas.getContext("2d");
  const statusEl = document.getElementById("status");
  const dot = document.getElementById("dot");
  const hud = document.getElementById("hud");
  const hudBtn = document.getElementById("hudBtn");
  const wsProto = location.protocol === "https:" ? "wss:" : "ws:";
  const wsUrl = `${wsProto}//${location.host}/ws?room=${encodeURIComponent(room)}&token=${encodeURIComponent(token)}&role=viewer&name=${encodeURIComponent(name)}`;

  hudBtn.onclick = (e) => {
    e.stopPropagation();
    const open = hud.classList.toggle("open");
    document.body.classList.toggle("hud-open", open);
  };
  document.addEventListener("click", (e) => {
    if (e.target && e.target.closest && (e.target.closest("#hud") || e.target.closest("#hudBtn"))) return;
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
  let relayAudioNextTime = 0;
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
  let streamReadySent = false;
  let swarmParentId = null;
  let swarmDepth = 0;
  const childPcs = new Map();
  let relayOutStream = null;
  const ICE_CFG = {
    iceServers: [
      { urls: "stun:stun.l.google.com:19302" },
      { urls: "stun:stun1.l.google.com:19302" },
      { urls: "stun:stun.cloudflare.com:3478" }
    ]
  };

  function markStreamReadyOnce() {
    if (streamReadySent || !ws || ws.readyState !== 1) return;
    streamReadySent = true;
    ws.send(JSON.stringify({ type: "stream-ready" }));
  }

  function getOutgoingStream() {
    if (relayMode) {
      if (!relayOutStream && typeof canvas.captureStream === "function") {
        try { relayOutStream = canvas.captureStream(60); } catch {}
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

  function activateRelayFallback(reason) {
    if (relayMode) return;
    if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
    if (!("VideoDecoder" in window)) {
      lastError = "WebCodecs (VideoDecoder) no soportado en este navegador.";
      setStatus("Sin WebCodecs para Relay", "err");
      return;
    }
    relayMode = true;
    relayReason = reason || "auto";
    if (pc) { try { pc.close(); } catch {} pc = null; }
    video.style.display = "none";
    canvas.style.display = "block";
    setStatus(`${hostLabel} • Conectando Relay…`);
    if (ws && ws.readyState === 1) {
      ws.send(JSON.stringify({ type: "relay-start", reason: relayReason }));
    }
  }

  function handleRelayAudio(buf) {
    const view = new DataView(buf);
    if (buf.byteLength < 15) return;
    const sampleRate = view.getUint32(1, true) || 48000;
    const channels = Math.max(1, Math.min(2, view.getUint16(5, true) || 2));
    const pcmBytes = buf.slice(7);
    const frameCount = Math.floor(pcmBytes.byteLength / (4 * channels));
    if (frameCount <= 0) return;
    relayRxAudio++;
    try {
      if (!relayAudioCtx) {
        const AC = window.AudioContext || window.webkitAudioContext;
        if (!AC) return;
        relayAudioCtx = new AC({ sampleRate });
        relayAudioNextTime = relayAudioCtx.currentTime + 0.06;
      }
      if (relayAudioCtx.state === "suspended") {
        relayAudioCtx.resume().catch(() => {});
      }
      const samples = new Float32Array(pcmBytes);
      const ab = relayAudioCtx.createBuffer(channels, frameCount, sampleRate);
      for (let ch = 0; ch < channels; ch++) {
        const out = ab.getChannelData(ch);
        for (let i = 0; i < frameCount; i++) out[i] = samples[i * channels + ch] || 0;
      }
      const src = relayAudioCtx.createBufferSource();
      src.buffer = ab;
      src.connect(relayAudioCtx.destination);
      const now = relayAudioCtx.currentTime;
      if (relayAudioNextTime < now || relayAudioNextTime > now + 0.25) {
        relayAudioNextTime = now + 0.05;
      }
      src.start(relayAudioNextTime);
      relayAudioNextTime += ab.duration;
    } catch {}
  }

  function handleRelayBinary(buf) {
    if (!relayMode) return;
    const u8 = new Uint8Array(buf);
    if (u8.byteLength < 10) return;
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
            setStatus(`${hostLabel} • En vivo (Relay)`, "ok");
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

  function bindCopyDiagBtn() {
    const btn = document.getElementById("sseCopyDiag");
    if (!btn) return;
    btn.onclick = (e) => {
      e.stopPropagation();
      navigator.clipboard?.writeText(lastSnapshotText).then(() => {
        btn.textContent = "Diagnóstico copiado ✓";
        setTimeout(() => { btn.textContent = "Copiar diagnóstico"; }, 1800);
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
        countCand(locCands, ev.candidate.candidate || "");
        if (swarmParentId) ws.send(JSON.stringify({ type: "swarm-ice", to: swarmParentId, candidate: ev.candidate }));
        else if (hostId) ws.send(JSON.stringify({ type: "ice-candidate", to: hostId, candidate: ev.candidate }));
      }
    };
    pc.oniceconnectionstatechange = () => {
      if (relayMode) return;
      const ist = pc.iceConnectionState;
      if (ist === "connected" || ist === "completed") {
        if (relayWatchdog) { clearTimeout(relayWatchdog); relayWatchdog = null; }
        setStatus(swarmParentId ? `${hostLabel} • En vivo (Swarm)` : `${hostLabel} • En vivo`, "ok");
        markStreamReadyOnce();
      } else if (ist === "checking") {
        setStatus(`${hostLabel} • Conectando P2P…`);
      } else if (ist === "failed") {
        if (!strictP2p) activateRelayFallback("ice-failed");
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
        setStatus(swarmParentId ? `${hostLabel} • En vivo (Swarm)` : `${hostLabel} • En vivo`, "ok");
        markStreamReadyOnce();
      } else if (st === "failed" && !strictP2p) {
        activateRelayFallback("conn-failed");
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
        hud.innerHTML =
          `<div><span class="muted">Modo:</span> Relay HTTPS (motivo: ${relayReason || "auto"})</div>` +
          `<div><span class="muted">Host GPU:</span> ${h.adapter || "?"} (${h.encoder || "?"} ${h.hardware ? "HW" : "SW"})</div>` +
          `<div><span class="muted">Host enc:</span> ${h.encodedFps ?? "?"} fps • ${h.packetsSent ?? "?"} pkts • ${h.keyframes ?? "?"} kf</div>` +
          (h.lastError ? `<div class="err"><span class="muted">Host err:</span> ${h.lastError}</div>` : "") +
          `<div><span class="muted">Srv relay:</span> ${r.sentPkts ?? "?"} pkts / ${r.sentKf ?? "?"} kf / drop:${r.dropped ?? 0}</div>` +
          `<div><span class="muted">Viewer RX:</span> ${relayRxPkts} pkts / ${relayRxKf} kf • ${mbps} Mbps</div>` +
          `<div><span class="muted">Decoder:</span> ${decoder ? decoder.state : "idle"} (${decoderCodec || "—"}) • ${relayW ? `${relayW}×${relayH}` : "—"} @ ${fps} fps</div>` +
          `<div><span class="muted">Frames dec.:</span> ${relayFrames} (err:${relayDecodeErrors})</div>` +
          `<div><span class="muted">ICE loc/rem:</span> h:${locCands.host} s:${locCands.srflx} / h:${remCands.host} s:${remCands.srflx}</div>` +
          (lastError ? `<div class="err"><span class="muted">Error:</span> ${lastError}</div>` : "") +
          (relayRxPkts === 0 && (h.packetsSent === 0) ? `<div class="warn">Host envía 0 frames (posible bloqueo de captura WGC o fullscreen exclusivo).</div>` : "") +
          `<button id="sseCopyDiag" class="copy-btn">Copiar diagnóstico</button>`;
        bindCopyDiagBtn();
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
        hud.innerHTML =
          `<div><span class="muted">Estado:</span> ${pc.connectionState} / ICE: ${pc.iceConnectionState}</div>` +
          `<div><span class="muted">Enlace:</span> ${swarmParentId ? `P2P Swarm (nivel ${swarmDepth})` : mode} (V:${vTracks} A:${aTracks})</div>` +
          (childPcs.size > 0 ? `<div><span class="muted">Compartiendo con:</span> ${childPcs.size}</div>` : "") +
          `<div><span class="muted">ICE loc:</span> h:${locCands.host} s:${locCands.srflx} r:${locCands.relay}</div>` +
          `<div><span class="muted">ICE rem:</span> h:${remCands.host} s:${remCands.srflx} r:${remCands.relay}</div>` +
          `<div><span class="muted">Vídeo:</span> ${res} @ ${fps} fps (${codec})</div>` +
          `<div><span class="muted">Frames dec.:</span> ${framesDec} • ${mbps} Mbps</div>` +
          `<div><span class="muted">RTT / Loss:</span> ${rtt} / ${loss} pkts</div>` +
          (lastError ? `<div class="err"><span class="muted">Error:</span> ${lastError}</div>` : "") +
          `<button id="sseCopyDiag" class="copy-btn">Copiar diagnóstico</button>`;
        bindCopyDiagBtn();
      } catch {}
    }, 1000);
  }

  function connect() {
    if (!room || !token) { setStatus("Falta room/token", "err"); return; }
    ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => {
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
        if (msg.type === "welcome") {
          hostLabel = `${msg.hostName || "Host"} • ${msg.sourceTitle || "Pantalla"}`;
          swarmParentId = msg.parentPeerId || null;
          swarmDepth = msg.swarmDepth || 0;
          setStatus(swarmParentId ? `${hostLabel} • Conectando Swarm…` : hostLabel);
          const h = (msg.peers || []).find(p => p.role === "host");
          if (h) hostId = h.peerId;
        } else if (msg.type === "swarm-add-child" && msg.childId) {
          addSwarmChild(msg.childId);
        } else if (msg.type === "swarm-offer" && msg.from && msg.sdp) {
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
              activateRelayFallback("ice-timeout-7s");
            }
          }, 7000);
        } else if (msg.type === "ice-candidate" && pc && msg.candidate) {
          countCand(remCands, msg.candidate.candidate || "");
          if (pc.remoteDescription && pc.remoteDescription.type) await pc.addIceCandidate(msg.candidate).catch(() => {});
          else pendingCandidates.push(msg.candidate);
        } else if (msg.type === "room-closed") {
          setStatus(msg.reason || "Transmisión finalizada", "err");
          if (pc) pc.close();
          for (const cpc of childPcs.values()) { try { cpc.close(); } catch {} }
          childPcs.clear();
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
      setStatus("Desconectado", "err");
      try {
        if (window.parent && window.parent !== window) {
          window.parent.postMessage({ type: "sse-stream-ended", host: hostLabel, reason: "ws-closed" }, "*");
        }
      } catch {}
    };
  }

  connect();
})();
</script>
</body>
</html>
"##;
