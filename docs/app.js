(() => {
  // 0. OS auto-detection for primary download button + cascade
  const BASE_DL = 'https://github.com/MVP-Savyn/ScreenShare-Enhanced/releases/latest/download/';
  const OS_DOWNLOADS = {
    windows: {
      label: 'Descargar para Windows (x64)',
      short: 'Windows (x64)',
      url: BASE_DL + 'ScreenShareEnhanced-win-x64.zip'
    },
    macos: {
      label: 'Descargar para macOS (Universal)',
      short: 'macOS (Universal)',
      url: BASE_DL + 'ScreenShareEnhanced-macos-universal.zip'
    },
    linux: {
      label: 'Descargar para Linux (x64)',
      short: 'Linux (Wayland / Hyprland)',
      url: BASE_DL + 'ScreenShareEnhanced-linux-x64.tar.gz'
    }
  };
  function detectVisitorOs() {
    const plat = (
      (navigator.userAgentData && navigator.userAgentData.platform) ||
      navigator.platform ||
      navigator.userAgent ||
      ''
    ).toLowerCase();
    if (plat.includes('mac') || plat.includes('darwin')) return 'macos';
    if (plat.includes('linux') || plat.includes('x11') || plat.includes('wayland') || plat.includes('arch') || plat.includes('ubuntu')) return 'linux';
    return 'windows';
  }
  const mainDlBtn = document.getElementById('mainOsDownloadBtn');
  const mainDlLbl = document.getElementById('mainOsDownloadLabel');
  const subDl1 = document.getElementById('subOsDownload1');
  const subLbl1 = document.getElementById('subOsDownloadLabel1');
  const subDl2 = document.getElementById('subOsDownload2');
  const subLbl2 = document.getElementById('subOsDownloadLabel2');
  if (mainDlBtn && mainDlLbl && subDl1 && subLbl1 && subDl2 && subLbl2) {
    const detected = detectVisitorOs();
    const order = [detected, ...['windows', 'macos', 'linux'].filter(k => k !== detected)];
    const [p, s1, s2] = order.map(k => OS_DOWNLOADS[k]);
    mainDlBtn.href = p.url;
    mainDlLbl.textContent = p.label;
    subDl1.href = s1.url;
    subLbl1.textContent = s1.short;
    subDl2.href = s2.url;
    subLbl2.textContent = s2.short;
  }

  // 1. Theme selector
  const themeBtns = document.querySelectorAll('.circle-btn[data-theme]');
  const savedTheme = localStorage.getItem('sse-site-theme');
  if (savedTheme) {
    document.body.dataset.theme = savedTheme;
    themeBtns.forEach(b => b.classList.toggle('active', b.dataset.theme === savedTheme));
  }
  themeBtns.forEach(btn => {
    btn.addEventListener('click', () => {
      const t = btn.dataset.theme || 'gold';
      document.body.dataset.theme = t;
      localStorage.setItem('sse-site-theme', t);
      themeBtns.forEach(b => b.classList.toggle('active', b === btn));
    });
  });

  // 2. Ambient background particles (golden mesh)
  const bgWrap = document.getElementById('bgCanvasWrap');
  const bgCanvas = document.getElementById('bgCanvas');
  const btnAnimar = document.getElementById('btnAnimar');
  let animOn = true;
  let bgRaf = null;

  if (btnAnimar && bgWrap) {
    btnAnimar.addEventListener('click', () => {
      animOn = !animOn;
      btnAnimar.classList.toggle('active', animOn);
      bgWrap.classList.toggle('active', animOn);
    });
  }

  function accentHex() {
    const t = document.body.dataset.theme;
    if (t === 'cyber') return '0, 212, 255';
    if (t === 'violet') return '167, 139, 250';
    return '245, 197, 66';
  }

  if (bgCanvas) {
    const ctx = bgCanvas.getContext('2d');
    const nodes = Array.from({ length: 44 }, () => ({
      x: Math.random(),
      y: Math.random(),
      vx: (Math.random() - 0.5) * 0.00026,
      vy: (Math.random() - 0.5) * 0.00026,
      r: 1.2 + Math.random() * 1.8
    }));

    function resizeBg() {
      bgCanvas.width = window.innerWidth;
      bgCanvas.height = window.innerHeight;
    }
    resizeBg();
    window.addEventListener('resize', resizeBg);

    function drawBg() {
      if (animOn && ctx) {
        const w = bgCanvas.width, h = bgCanvas.height;
        const rgb = accentHex();
        ctx.clearRect(0, 0, w, h);
        for (const n of nodes) {
          n.x += n.vx; n.y += n.vy;
          if (n.x < 0 || n.x > 1) n.vx *= -1;
          if (n.y < 0 || n.y > 1) n.vy *= -1;
        }
        ctx.lineWidth = 1;
        for (let i = 0; i < nodes.length; i++) {
          for (let j = i + 1; j < nodes.length; j++) {
            const dx = (nodes[i].x - nodes[j].x) * w;
            const dy = (nodes[i].y - nodes[j].y) * h;
            const d = Math.hypot(dx, dy);
            if (d < 155) {
              ctx.strokeStyle = `rgba(${rgb}, ${(1 - d / 155) * 0.14})`;
              ctx.beginPath();
              ctx.moveTo(nodes[i].x * w, nodes[i].y * h);
              ctx.lineTo(nodes[j].x * w, nodes[j].y * h);
              ctx.stroke();
            }
          }
        }
        for (const n of nodes) {
          ctx.fillStyle = `rgba(${rgb}, 0.45)`;
          ctx.beginPath();
          ctx.arc(n.x * w, n.y * h, n.r, 0, Math.PI * 2);
          ctx.fill();
        }
      }
      bgRaf = requestAnimationFrame(drawBg);
    }
    bgRaf = requestAnimationFrame(drawBg);
  }

  // 3. Interactive P2P Swarm Tree Visualizer (index.html)
  const swarmCanvas = document.getElementById('swarmCanvas');
  const swarmRange = document.getElementById('swarmRange');
  const swarmCountOut = document.getElementById('swarmCountOut');
  const hostUploadOut = document.getElementById('hostUploadOut');
  const swarmDepthOut = document.getElementById('swarmDepthOut');
  const HOST_DIRECT_LIMIT = 6;
  const MAX_CHILDREN = 3;

  function drawSwarm(totalViewers) {
    if (!swarmCanvas) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const rect = swarmCanvas.getBoundingClientRect();
    const w = Math.max(320, rect.width || 900);
    const h = 290;
    swarmCanvas.width = w * dpr;
    swarmCanvas.height = h * dpr;
    const ctx = swarmCanvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    // Build levels: Level 0 = Host, Level 1 = up to 6 direct, Level 2 = up to 18 swarm, Level 3 = overflow
    const levels = [[{ id: 'HOST', kind: 'host' }]];
    let rem = totalViewers;
    const l1Count = Math.min(rem, HOST_DIRECT_LIMIT);
    rem -= l1Count;
    const l1 = Array.from({ length: l1Count }, (_, i) => ({ id: `D${i + 1}`, kind: 'direct', parent: 0 }));
    if (l1.length) levels.push(l1);

    const maxL2 = l1Count * MAX_CHILDREN;
    const l2Count = Math.min(rem, maxL2);
    rem -= l2Count;
    const l2 = Array.from({ length: l2Count }, (_, i) => ({
      id: `S${i + 1}`,
      kind: 'swarm',
      parent: Math.floor(i / MAX_CHILDREN)
    }));
    if (l2.length) levels.push(l2);

    const l3Count = Math.min(rem, l2Count * MAX_CHILDREN);
    const l3 = Array.from({ length: l3Count }, (_, i) => ({
      id: `M${i + 1}`,
      kind: 'swarm2',
      parent: Math.floor(i / MAX_CHILDREN)
    }));
    if (l3.length) levels.push(l3);

    const rowGap = h / (levels.length + 0.4);
    const coords = levels.map((lvl, li) => {
      const y = rowGap * (li + 0.72);
      return lvl.map((node, ni) => {
        const pad = 42;
        const usable = w - pad * 2;
        const x = lvl.length === 1 ? w / 2 : pad + (usable * ni) / (lvl.length - 1);
        return { ...node, x, y };
      });
    });

    const rgb = accentHex();
    // Draw edges
    for (let li = 1; li < coords.length; li++) {
      for (const n of coords[li]) {
        const p = coords[li - 1][n.parent];
        if (!p) continue;
        ctx.strokeStyle = li === 1 ? `rgba(${rgb}, 0.58)` : 'rgba(56, 189, 248, 0.48)';
        ctx.lineWidth = li === 1 ? 1.8 : 1.2;
        ctx.beginPath();
        ctx.moveTo(p.x, p.y);
        ctx.lineTo(n.x, n.y);
        ctx.stroke();
      }
    }

    // Draw nodes
    for (let li = 0; li < coords.length; li++) {
      for (const n of coords[li]) {
        const r = li === 0 ? 22 : li === 1 ? 12 : Math.max(6, 10 - li * 1.5);
        ctx.beginPath();
        ctx.arc(n.x, n.y, r, 0, Math.PI * 2);
        if (li === 0) {
          ctx.fillStyle = `rgb(${rgb})`;
          ctx.shadowColor = `rgba(${rgb}, 0.65)`;
          ctx.shadowBlur = 18;
        } else if (li === 1) {
          ctx.fillStyle = '#22c55e';
          ctx.shadowColor = 'rgba(34, 197, 94, 0.45)';
          ctx.shadowBlur = 10;
        } else {
          ctx.fillStyle = '#38bdf8';
          ctx.shadowBlur = 6;
        }
        ctx.fill();
        ctx.shadowBlur = 0;
        if (li === 0) {
          ctx.fillStyle = '#09090d';
          ctx.font = '800 9px JetBrains Mono, monospace';
          ctx.textAlign = 'center';
          ctx.textBaseline = 'middle';
          ctx.fillText('HOST', n.x, n.y);
        }
      }
    }

    const hostStreams = Math.min(totalViewers, HOST_DIRECT_LIMIT);
    const estMbps = hostStreams * 8;
    const depth = levels.length - 1;
    if (swarmCountOut) swarmCountOut.textContent = String(totalViewers);
    if (hostUploadOut) hostUploadOut.textContent = `${hostStreams} / ${HOST_DIRECT_LIMIT} (~${estMbps} Mbps máx.)`;
    if (swarmDepthOut) swarmDepthOut.textContent = String(depth);
  }

  if (swarmRange && swarmCanvas) {
    drawSwarm(Number(swarmRange.value));
    swarmRange.addEventListener('input', () => drawSwarm(Number(swarmRange.value)));
    window.addEventListener('resize', () => drawSwarm(Number(swarmRange.value)));
    themeBtns.forEach(b => b.addEventListener('click', () => setTimeout(() => drawSwarm(Number(swarmRange.value)), 30)));
  }

  // 4. Copy buttons
  document.querySelectorAll('[data-copy]').forEach(btn => {
    btn.addEventListener('click', async () => {
      const text = btn.getAttribute('data-copy') || '';
      try {
        await navigator.clipboard.writeText(text);
        const old = btn.textContent;
        btn.textContent = '¡Copiado!';
        setTimeout(() => { btn.textContent = old; }, 1400);
      } catch {}
    });
  });

  // 5. Scroll spy for side-index-nav & docs-sidebar
  const spyLinks = Array.from(document.querySelectorAll('.side-index-dot, .docs-side-link'));
  const targets = spyLinks
    .map(a => {
      const id = (a.getAttribute('href') || '').replace(/^#/, '');
      return id ? { link: a, el: document.getElementById(id) } : null;
    })
    .filter(Boolean);

  if (targets.length) {
    const onScroll = () => {
      const y = window.scrollY + 140;
      let active = targets[0];
      for (const item of targets) {
        if (item.el.offsetTop <= y) active = item;
      }
      spyLinks.forEach(a => a.classList.remove('active'));
      if (active) active.link.classList.add('active');
    };
    window.addEventListener('scroll', onScroll, { passive: true });
    onScroll();
  }
})();
