/**
 * Automated E2E smoke test for screenshare-daemon.
 * Spawns the real compiled binary on ephemeral ports and verifies:
 *  - ready JSON handshake
 *  - /health returns 200
 *  - /api/capabilities rejects missing token (401) and accepts valid token (200)
 *  - /api/room/create works with preferTunnel=false
 *  - /api/room-alive returns 200 { alive: true } for valid room+token and 404 for invalid token
 *  - /ws viewer receives "welcome" JSON
 *  - /api/room/close makes /api/room-alive return 404 { alive: false }
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const exe = process.platform === "win32" ? "screenshare-daemon.exe" : "screenshare-daemon";
const candidates = [
    path.resolve("daemon/target/release", exe),
    path.resolve("release-out/addon-dist/bin", exe),
    path.resolve("daemon/target/debug", exe)
];
const bin = candidates.find(p => fs.existsSync(p));
assert.ok(bin, `No screenshare-daemon binary found in: ${candidates.join(", ")}`);

const token = crypto.randomBytes(32).toString("hex");
const child = spawn(bin, ["--port", "0", "--control-port", "0", "--parent-pid", String(process.pid)], {
    env: { ...process.env, SCREENSHARE_DAEMON_TOKEN: token },
    stdio: ["pipe", "pipe", "pipe"]
});

async function waitReady() {
    return new Promise((resolve, reject) => {
        let buf = "";
        const timer = setTimeout(() => reject(new Error("Daemon startup timeout")), 10_000);
        child.stdout.on("data", chunk => {
            buf += String(chunk);
            const nl = buf.indexOf("\n");
            if (nl >= 0) {
                clearTimeout(timer);
                resolve(JSON.parse(buf.slice(0, nl).trim()));
            }
        });
        child.once("error", err => { clearTimeout(timer); reject(err); });
        child.once("exit", code => { clearTimeout(timer); reject(new Error(`Daemon exited early code=${code}`)); });
    });
}

try {
    const info = await waitReady();
    assert.ok(info.ready && info.controlPort > 0 && info.mediaPort > 0, "Invalid ready JSON");
    const ctrl = `http://127.0.0.1:${info.controlPort}`;
    const pub = `http://127.0.0.1:${info.mediaPort}`;

    // 1. Public /health (tiny retry while axum::serve finishes first accept poll)
    let health;
    for (let attempt = 0; attempt < 10; attempt++) {
        try {
            health = await fetch(`${pub}/health`);
            break;
        } catch (err) {
            if (attempt === 9) throw err;
            await new Promise(r => setTimeout(r, 80));
        }
    }
    assert.equal(health.status, 200);

    // 2. Control auth enforcement
    const unauth = await fetch(`${ctrl}/api/capabilities`);
    assert.equal(unauth.status, 401);
    const capsRes = await fetch(`${ctrl}/api/capabilities`, {
        headers: { "X-ScreenShare-Token": token }
    });
    assert.equal(capsRes.status, 200);
    const caps = await capsRes.json();
    assert.ok(caps.os && caps.cpuCores >= 1);

    // 3. Create room (no tunnel in smoke test)
    const createRes = await fetch(`${ctrl}/api/room/create`, {
        method: "POST",
        headers: { "X-ScreenShare-Token": token, "Content-Type": "application/json" },
        body: JSON.stringify({
            hostName: "SmokeHost",
            profile: "auto",
            sourceTitle: "SmokeTest",
            preferTunnel: false
        })
    });
    assert.equal(createRes.status, 200);
    const room = await createRes.json();
    assert.ok(room.roomId && room.joinToken && room.previewToken);
    assert.notEqual(room.previewToken, room.joinToken, "previewToken must differ from joinToken");

    // 4. /api/room-alive & /preview.jpg token isolation checks
    const aliveOk = await fetch(`${pub}/api/room-alive?room=${room.roomId}&token=${room.joinToken}`);
    assert.equal(aliveOk.status, 200);
    assert.equal((await aliveOk.json()).alive, true);

    const aliveBad = await fetch(`${pub}/api/room-alive?room=${room.roomId}&token=badtoken`);
    assert.equal(aliveBad.status, 404);
    assert.equal((await aliveBad.json()).alive, false);

    // /preview.jpg MUST reject joinToken (so Discord proxy cache never holds live joinToken)
    const prevJoinRejected = await fetch(`${pub}/preview.jpg?room=${room.roomId}&token=${room.joinToken}`);
    assert.equal(prevJoinRejected.status, 403);
    // /preview.jpg with previewToken returns 404 (no image uploaded) instead of 403
    const prevTokAllowed = await fetch(`${pub}/preview.jpg?room=${room.roomId}&token=${room.previewToken}`);
    assert.equal(prevTokAllowed.status, 404);

    // 5. WebSocket viewer welcome check (uses global WebSocket in Node 22+)
    if (typeof WebSocket !== "undefined") {
        await new Promise((resolve, reject) => {
            const ws = new WebSocket(`ws://127.0.0.1:${info.mediaPort}/ws?room=${room.roomId}&token=${room.joinToken}&role=viewer&name=SmokeViewer`);
            const t = setTimeout(() => { ws.close(); reject(new Error("WS welcome timeout")); }, 5000);
            ws.onmessage = ev => {
                const msg = JSON.parse(String(ev.data));
                if (msg.type === "welcome") {
                    clearTimeout(t);
                    assert.equal(msg.roomId, room.roomId);
                    assert.ok(Array.isArray(msg.iceServers) && msg.iceServers.length > 0, "welcome missing iceServers");
                    ws.close();
                    resolve();
                }
            };
            ws.onerror = err => { clearTimeout(t); reject(err); };
        });
    }

    // 6. Close room -> /api/room-alive becomes 404
    const closeRes = await fetch(`${ctrl}/api/room/close`, {
        method: "POST",
        headers: { "X-ScreenShare-Token": token }
    });
    assert.equal(closeRes.status, 200);
    const aliveAfter = await fetch(`${pub}/api/room-alive?room=${room.roomId}&token=${room.joinToken}`);
    assert.equal(aliveAfter.status, 404);

    console.log("E2E SMOKE PASS:", { os: caps.os, controlPort: info.controlPort, mediaPort: info.mediaPort });
} finally {
    try { child.kill(); } catch {}
}
