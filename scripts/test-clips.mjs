import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createRequire } from "node:module";
import esbuild from "esbuild";

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sse-clip-test-"));
const bundledPath = path.join(tmpDir, "clipSpool.cjs");
const videosDir = path.join(tmpDir, "Videos");
fs.mkdirSync(videosDir, { recursive: true });

try {
    await esbuild.build({
        entryPoints: ["plugin/clipSpool.ts"],
        bundle: true,
        platform: "node",
        format: "cjs",
        target: "node20",
        outfile: bundledPath,
        logLevel: "silent"
    });

    const require = createRequire(import.meta.url);
    const clip = require(bundledPath);

    // 1. Adaptive RAM cushion math
    const fast = clip.computeCushionTargetBytes(5_000_000, 120_000_000, 12);
    assert.equal(fast.slowDisk, false);
    assert.equal(fast.targetBytes, 16 * 1024 * 1024);

    // Slow disk: 1440p80 (~3.5 MB/s) hitting a saturated 2.0 MB/s USB disk with 600ms latency
    const slow = clip.computeCushionTargetBytes(3_500_000, 2_000_000, 600);
    assert.equal(slow.slowDisk, true);
    assert.ok(slow.targetBytes > 16 * 1024 * 1024, "cushion should expand on slow disk");
    assert.ok(slow.targetBytes <= 128 * 1024 * 1024, "cushion must stay capped at 128 MB");

    // Extreme stall stays strictly capped at 128 MB
    const stall = clip.computeCushionTargetBytes(20_000_000, 100_000, 5_000);
    assert.equal(stall.slowDisk, true);
    assert.equal(stall.targetBytes, 128 * 1024 * 1024);

    // 2. WebM Cluster Timecode in-place rebasing
    const cluster = Buffer.from([
        0x1F, 0x43, 0xB6, 0x75, // Cluster ID
        0x90,                   // Size = 16
        0xE7, 0x82, 0x27, 0x10, // Timecode = 10000 ms (u16BE)
        0xA3, 0x84, 0x81, 0x00, 0x00, 0x80 // Dummy SimpleBlock
    ]);
    const origLen = cluster.length;
    clip.patchWebmClustersTimecode(cluster, 6000);
    assert.equal(cluster.length, origLen);
    assert.equal(cluster.readUInt16BE(7), 4000);

    // 3. Disk spool lifecycle + Relay SGOP -> valid fMP4 assembly
    const sid = `test_${Date.now().toString(36)}`;
    const init = clip.initClipSession(sid);
    assert.equal(init.ok, true);

    // Build synthetic SGOP chunk with valid Annex-B SPS + PPS + IDR + Opus frame
    function makeSgop(frames) {
        let total = 10;
        for (const f of frames) total += 14 + f.data.length;
        const buf = Buffer.allocUnsafe(total);
        buf.write("SGOP", 0, 4, "ascii");
        buf[4] = 1;
        buf[5] = 0;
        buf.writeUInt32LE(frames.length, 6);
        let p = 10;
        for (const f of frames) {
            buf[p] = f.kind;
            buf[p + 1] = f.isKey ? 1 : 0;
            buf.writeBigUInt64LE(BigInt(f.ptsUs), p + 2);
            buf.writeUInt32LE(f.data.length, p + 10);
            f.data.copy(buf, p + 14);
            p += 14 + f.data.length;
        }
        return buf;
    }

    const annexBIdr = Buffer.from([
        0x00, 0x00, 0x00, 0x01, 0x67, 0x4D, 0x00, 0x2A, 0x95, 0xA8, // SPS
        0x00, 0x00, 0x00, 0x01, 0x68, 0xEE, 0x3C, 0x80,             // PPS
        0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, 0x10        // IDR
    ]);
    const annexBDelta = Buffer.from([
        0x00, 0x00, 0x00, 0x01, 0x41, 0x9A, 0x22, 0x01
    ]);
    const opusDummy = Buffer.from([0xFC, 0xFF, 0xFE, 0x01, 0x02]);

    const gop1 = makeSgop([
        { kind: 0, isKey: true, ptsUs: 1_000_000, data: annexBIdr },
        { kind: 0, isKey: false, ptsUs: 1_016_667, data: annexBDelta },
        { kind: 1, isKey: true, ptsUs: 1_000_000, data: opusDummy }
    ]);
    const gop2 = makeSgop([
        { kind: 0, isKey: true, ptsUs: 1_033_334, data: annexBIdr },
        { kind: 1, isKey: true, ptsUs: 1_020_000, data: opusDummy }
    ]);

    const spillRes = await clip.spillClipChunk(sid, 1, gop1);
    assert.equal(spillRes.ok, true);
    assert.equal(spillRes.bytes, gop1.length);
    assert.ok(spillRes.throughputBps > 0);

    const saved = await clip.saveAssembledClip({
        sessionId: sid,
        hostName: "Test Host 1440p",
        ext: "mp4",
        format: "sgop-mp4",
        videoWidth: 2560,
        videoHeight: 1440,
        parts: [
            { kind: "disk", chunkId: 1 },
            { kind: "ram", data: new Uint8Array(gop2) }
        ]
    }, videosDir);

    assert.equal(saved.ok, true, saved.error);
    assert.ok(saved.path && fs.existsSync(saved.path));
    const mp4 = fs.readFileSync(saved.path);
    assert.equal(mp4.subarray(4, 8).toString("ascii"), "ftyp");

    // Walk top-level MP4 boxes and verify exact moof/trun data_offset points to mdat payload
    let off = 0;
    const boxes = [];
    while (off + 8 <= mp4.length) {
        const size = mp4.readUInt32BE(off);
        const type = mp4.subarray(off + 4, off + 8).toString("ascii");
        assert.ok(size >= 8 && off + size <= mp4.length, `Invalid box ${type} size=${size}`);
        boxes.push({ type, off, size });
        if (type === "moof") {
            const vDataOffset = mp4.readInt32BE(off + 84);
            const nextMdatSize = mp4.readUInt32BE(off + size);
            const nextMdatType = mp4.subarray(off + size + 4, off + size + 8).toString("ascii");
            assert.equal(nextMdatType, "mdat");
            assert.equal(vDataOffset, size + 8, "video trun data_offset must point to mdat payload");
            assert.ok(nextMdatSize > 8);
        }
        off += size;
    }
    assert.deepEqual(boxes.map(b => b.type), ["ftyp", "moov", "moof", "mdat", "moof", "mdat"]);

    // Verify cleanup deletes disk spool completely
    assert.equal(clip.cleanupClipSession(sid).ok, true);
    assert.equal(fs.existsSync(init.spoolDir), false);

    // 4. Silent first GOP + audio in second GOP must STILL include Opus track and valid offsets
    const sid2 = `test_a_${Date.now().toString(36)}`;
    assert.equal(clip.initClipSession(sid2).ok, true);
    const silentGop1 = makeSgop([
        { kind: 0, isKey: true, ptsUs: 2_000_000, data: annexBIdr }
    ]);
    const audioGop2 = makeSgop([
        { kind: 0, isKey: true, ptsUs: 2_033_334, data: annexBIdr },
        { kind: 1, isKey: true, ptsUs: 2_040_000, data: opusDummy }
    ]);
    const savedLateAudio = await clip.saveAssembledClip({
        sessionId: sid2,
        hostName: "SilentStart",
        ext: "mp4",
        format: "sgop-mp4",
        videoWidth: 1920,
        videoHeight: 1080,
        parts: [
            { kind: "ram", data: new Uint8Array(silentGop1) },
            { kind: "ram", data: new Uint8Array(audioGop2) }
        ]
    }, videosDir);
    assert.equal(savedLateAudio.ok, true, savedLateAudio.error);
    const mp4Late = fs.readFileSync(savedLateAudio.path);
    assert.ok(mp4Late.includes(Buffer.from("Opus")), "moov must include Opus track when audio arrives in GOP 2");
    assert.equal(clip.cleanupClipSession(sid2).ok, true);

    // 5. Security bounds validation
    const badSid = await clip.spillClipChunk("../escape", 1, gop1);
    assert.equal(badSid.ok, false);
    const badData = await clip.spillClipChunk(sid, 1, "not-a-buffer");
    assert.equal(badData.ok, false);
    const emptyParts = await clip.saveAssembledClip({
        sessionId: sid, hostName: "x", ext: "webm", format: "webm-clusters", parts: []
    }, videosDir);
    assert.equal(emptyParts.ok, false);

    // 6. Verify watch_html.rs contains zero emoji pictographs
    const watchHtmlSrc = fs.readFileSync("daemon/src/watch_html.rs", "utf8");
    assert.equal(/[\u2600-\u27BF]|[\u{1F300}-\u{1FAFF}]/u.test(watchHtmlSrc), false, "watch_html.rs must not contain emojis");

    console.log("CLIP TESTS PASS:", {
        fastCushionMB: fast.targetBytes / (1024 * 1024),
        slowCushionMB: (slow.targetBytes / (1024 * 1024)).toFixed(1),
        mp4Bytes: mp4.length,
        lateAudioOpusIncluded: true,
        securityChecks: "ok",
        emojiFreeWatchHtml: true,
        boxes: boxes.map(b => b.type)
    });
} finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
}
