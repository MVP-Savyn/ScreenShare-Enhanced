import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const MAX_SESSION_SPOOL_BYTES = 2 * 1024 * 1024 * 1024; // 2 GB hard ceiling per session
const MAX_SINGLE_CHUNK_BYTES = 64 * 1024 * 1024; // 64 MB cap per single chunk
const MAX_SAVE_PARTS = 2048;
const MAX_INIT_BYTES = 4 * 1024 * 1024;
const MIN_FREE_DISK_BYTES = 1024 * 1024 * 1024; // Keep at least 1 GB free on target drive
const ORPHAN_MAX_AGE_MS = 6 * 60 * 60 * 1000; // Clean leftover spool folders older than 6h

const SAFE_SESSION_RE = /^[a-zA-Z0-9_-]{4,64}$/;

export interface ClipDiskSession {
    sessionId: string;
    dir: string;
    chunks: Map<number, { file: string; bytes: number }>;
    totalBytes: number;
    createdAtMs: number;
    activeSaves: number;
    pendingCleanup: boolean;
}

export interface ClipSavePartDisk {
    kind: "disk";
    chunkId: number;
    timecodeBaseMs?: number;
}

export interface ClipSavePartRam {
    kind: "ram";
    data: Uint8Array;
    timecodeBaseMs?: number;
}

export type ClipSavePart = ClipSavePartDisk | ClipSavePartRam;

export interface ClipSavePayload {
    sessionId: string;
    hostName: string;
    ext: "mp4" | "webm";
    /** Optional WebM initSegment bytes */
    initBytes?: Uint8Array | null;
    /** Relay SGOP mode (zero-CPU remux to fMP4) vs raw WebM cluster concatenation */
    format?: "sgop-mp4" | "webm-clusters";
    /** Base timecode in ms to subtract from each WebM Cluster's 0xE7 Timecode element */
    baseTimecodeMs?: number;
    /** Optional frame dimensions for Relay fMP4 header */
    videoWidth?: number;
    videoHeight?: number;
    parts: ClipSavePart[];
}

export interface ClipSpillResult {
    ok: boolean;
    bytes: number;
    writeMs: number;
    throughputBps: number;
    diskFreeBytes: number;
    spoolBytes: number;
    error?: string;
}

export interface ClipSaveResult {
    ok: boolean;
    path?: string;
    sizeBytes?: number;
    error?: string;
}

const sessions = new Map<string, ClipDiskSession>();
let orphanCleanedOnce = false;

/**
 * Adaptive RAM cushion formula (mirrored in watch_html.rs for browser OPFS spill).
 * Expands above baseCushionBytes when disk write throughput cannot keep pace with stream bitrate
 * or write latency spikes, capped safely at maxCushionBytes so memory stays bounded.
 */
export function computeCushionTargetBytes(
    incomingBps: number,
    diskThroughputEwmaBps: number,
    writeLatencyEwmaMs: number,
    baseCushionBytes = 16 * 1024 * 1024,
    maxCushionBytes = 128 * 1024 * 1024
): { targetBytes: number; slowDisk: boolean } {
    const safeIncoming = Math.max(0, incomingBps);
    const hasDiskSample = diskThroughputEwmaBps > 0;
    const lowThroughput = hasDiskSample && safeIncoming > 0 && diskThroughputEwmaBps < safeIncoming * 1.5;
    const highLatency = writeLatencyEwmaMs > 250;
    if (!lowThroughput && !highLatency) {
        return { targetBytes: baseCushionBytes, slowDisk: false };
    }
    const deficitBps = Math.max(0, safeIncoming * 1.3 - (hasDiskSample ? diskThroughputEwmaBps : 0));
    const latencyPenaltyBytes = highLatency
        ? Math.min(maxCushionBytes - baseCushionBytes, Math.round(((writeLatencyEwmaMs - 250) / 1000) * Math.max(safeIncoming, 4_000_000)))
        : 0;
    const rawTarget = baseCushionBytes + Math.round(deficitBps * 8) + latencyPenaltyBytes;
    const clamped = Math.max(baseCushionBytes, Math.min(maxCushionBytes, rawTarget));
    return { targetBytes: clamped, slowDisk: true };
}

function resolveSpoolRoot(): string {
    const home = os.homedir();
    let base: string;
    if (process.platform === "win32") {
        base = process.env.LOCALAPPDATA || path.join(home, "AppData", "Local");
    } else if (process.platform === "darwin") {
        base = path.join(home, "Library", "Application Support");
    } else {
        base = process.env.XDG_DATA_HOME || path.join(home, ".local", "share");
    }
    return path.join(base, "ScreenShareEnhanced", "clip-buffer");
}

function sanitizeSessionId(raw: string): string | null {
    const s = String(raw || "").trim();
    return SAFE_SESSION_RE.test(s) ? s : null;
}

function sanitizeFileSegment(raw: string): string {
    const cleaned = String(raw || "Stream")
        .replace(/[<>:"/\\|?*\x00-\x1f]/g, "_")
        .replace(/\s+/g, "_")
        .replace(/_+/g, "_")
        .replace(/^_+|_+$/g, "")
        .slice(0, 48);
    return cleaned || "Stream";
}

function getFreeDiskBytes(targetPath: string): number {
    try {
        const st = (fs as any).statfsSync?.(targetPath);
        if (st && typeof st.bavail === "number" && typeof st.bsize === "number") {
            return st.bavail * st.bsize;
        }
        if (st && typeof st.bavail === "bigint" && typeof st.bsize === "bigint") {
            return Number(st.bavail * st.bsize);
        }
    } catch {}
    return -1;
}

export function cleanupOrphanClipSpools(): void {
    const root = resolveSpoolRoot();
    try {
        if (!fs.existsSync(root)) return;
        const now = Date.now();
        for (const entry of fs.readdirSync(root)) {
            if (sessions.has(entry)) continue;
            const full = path.join(root, entry);
            try {
                const st = fs.statSync(full);
                if (st.isDirectory() && now - st.mtimeMs > ORPHAN_MAX_AGE_MS) {
                    fs.rmSync(full, { recursive: true, force: true });
                }
            } catch {}
        }
    } catch {}
}

export function initClipSession(rawSessionId: string): { ok: boolean; spoolDir: string; diskFreeBytes: number } {
    const sessionId = sanitizeSessionId(rawSessionId);
    if (!sessionId) return { ok: false, spoolDir: "", diskFreeBytes: 0 };

    if (!orphanCleanedOnce) {
        orphanCleanedOnce = true;
        cleanupOrphanClipSpools();
    }

    const root = resolveSpoolRoot();
    const dir = path.join(root, sessionId);
    try {
        fs.mkdirSync(dir, { recursive: true });
        if (!sessions.has(sessionId)) {
            sessions.set(sessionId, {
                sessionId,
                dir,
                chunks: new Map(),
                totalBytes: 0,
                createdAtMs: Date.now(),
                activeSaves: 0,
                pendingCleanup: false
            });
        }
        return { ok: true, spoolDir: dir, diskFreeBytes: getFreeDiskBytes(dir) };
    } catch {
        return { ok: false, spoolDir: "", diskFreeBytes: 0 };
    }
}

export async function spillClipChunk(
    rawSessionId: string,
    chunkId: number,
    data: Uint8Array | ArrayBuffer
): Promise<ClipSpillResult> {
    const sessionId = sanitizeSessionId(rawSessionId);
    const id = Math.floor(Number(chunkId));
    let buf: Buffer | null = null;
    if (data instanceof Uint8Array) {
        buf = Buffer.from(data.buffer, data.byteOffset, data.byteLength);
    } else if (data instanceof ArrayBuffer) {
        buf = Buffer.from(data);
    }

    if (!sessionId || !Number.isFinite(id) || id < 0 || !buf || buf.length === 0 || buf.length > MAX_SINGLE_CHUNK_BYTES) {
        return { ok: false, bytes: 0, writeMs: 0, throughputBps: 0, diskFreeBytes: 0, spoolBytes: 0, error: "invalid_args" };
    }

    let sess = sessions.get(sessionId);
    if (!sess) {
        const init = initClipSession(sessionId);
        if (!init.ok) {
            return { ok: false, bytes: 0, writeMs: 0, throughputBps: 0, diskFreeBytes: 0, spoolBytes: 0, error: "init_failed" };
        }
        sess = sessions.get(sessionId)!;
    }
    if (sess.pendingCleanup) {
        return { ok: false, bytes: 0, writeMs: 0, throughputBps: 0, diskFreeBytes: 0, spoolBytes: sess.totalBytes, error: "session_closing" };
    }

    const free = getFreeDiskBytes(sess.dir);
    if (free >= 0 && free - buf.length < MIN_FREE_DISK_BYTES) {
        return {
            ok: false,
            bytes: 0,
            writeMs: 0,
            throughputBps: 0,
            diskFreeBytes: free,
            spoolBytes: sess.totalBytes,
            error: "low_disk_space"
        };
    }

    const prev = sess.chunks.get(id);
    const nextTotal = sess.totalBytes - (prev?.bytes || 0) + buf.length;
    if (nextTotal > MAX_SESSION_SPOOL_BYTES) {
        return {
            ok: false,
            bytes: 0,
            writeMs: 0,
            throughputBps: 0,
            diskFreeBytes: free,
            spoolBytes: sess.totalBytes,
            error: "spool_cap_reached"
        };
    }

    const filePath = path.resolve(sess.dir, `seg_${String(id).padStart(7, "0")}.bin`);
    if (!filePath.startsWith(path.resolve(sess.dir) + path.sep)) {
        return { ok: false, bytes: 0, writeMs: 0, throughputBps: 0, diskFreeBytes: free, spoolBytes: sess.totalBytes, error: "invalid_path" };
    }
    const t0 = performance.now();
    try {
        const fh = await fs.promises.open(filePath, "w");
        try {
            let offset = 0;
            while (offset < buf.length) {
                const { bytesWritten } = await fh.write(buf, offset, buf.length - offset);
                if (bytesWritten <= 0) throw new Error("short_write");
                offset += bytesWritten;
            }
        } finally {
            await fh.close();
        }
    } catch (err: any) {
        try { fs.unlinkSync(filePath); } catch {}
        return {
            ok: false,
            bytes: 0,
            writeMs: Math.max(0.1, performance.now() - t0),
            throughputBps: 0,
            diskFreeBytes: free,
            spoolBytes: sess.totalBytes,
            error: err?.message || "write_failed"
        };
    }

    const writeMs = Math.max(0.25, performance.now() - t0);
    const throughputBps = (buf.length * 1000) / writeMs;
    if (prev) sess.totalBytes -= prev.bytes;
    sess.chunks.set(id, { file: filePath, bytes: buf.length });
    sess.totalBytes += buf.length;

    return {
        ok: true,
        bytes: buf.length,
        writeMs,
        throughputBps,
        diskFreeBytes: free >= 0 ? Math.max(0, free - buf.length) : -1,
        spoolBytes: sess.totalBytes
    };
}

export function deleteClipChunk(rawSessionId: string, chunkId: number): { ok: boolean } {
    const sessionId = sanitizeSessionId(rawSessionId);
    const id = Math.floor(Number(chunkId));
    if (!sessionId || !Number.isFinite(id) || id < 0) return { ok: false };
    const sess = sessions.get(sessionId);
    if (!sess) return { ok: true };
    const entry = sess.chunks.get(id);
    if (!entry) return { ok: true };
    sess.chunks.delete(id);
    sess.totalBytes = Math.max(0, sess.totalBytes - entry.bytes);
    try { fs.unlinkSync(entry.file); } catch {}
    return { ok: true };
}

export function cleanupClipSession(rawSessionId: string): { ok: boolean } {
    const sessionId = sanitizeSessionId(rawSessionId);
    if (!sessionId) return { ok: false };
    const sess = sessions.get(sessionId);
    const dir = sess?.dir || path.join(resolveSpoolRoot(), sessionId);
    if (sess && sess.activeSaves > 0) {
        sess.pendingCleanup = true;
        return { ok: true };
    }
    sessions.delete(sessionId);
    try {
        if (fs.existsSync(dir)) {
            fs.rmSync(dir, { recursive: true, force: true });
        }
        return { ok: true };
    } catch {
        return { ok: false };
    }
}

export function cleanupAllClipSessions(): void {
    for (const [id, sess] of Array.from(sessions.entries())) {
        sess.activeSaves = 0;
        sess.pendingCleanup = false;
        cleanupClipSession(id);
    }
}

// ---------- WebM Cluster Timecode Rebaser (in-place, preserves exact byte length) ----------

function readEbmlVint(buf: Buffer, pos: number, maskLenBit: boolean): { value: number; len: number } | null {
    if (pos >= buf.length) return null;
    const first = buf[pos];
    if (first === 0) return null;
    let len = 1;
    let mask = 0x80;
    while (len <= 8 && (first & mask) === 0) {
        len++;
        mask >>= 1;
    }
    if (len > 8 || pos + len > buf.length) return null;
    let val = maskLenBit ? (first & (mask - 1)) : first;
    for (let i = 1; i < len; i++) {
        val = val * 256 + buf[pos + i];
    }
    return { value: val, len };
}

/**
 * Subtracts `baseTimecodeMs` from every WebM Cluster's Timecode (0xE7) element inside `chunk`
 * in-place so the resulting clip starts cleanly at 0:00 without re-encoding or reallocating.
 */
export function patchWebmClustersTimecode(chunk: Buffer, baseTimecodeMs: number): void {
    if (!Number.isFinite(baseTimecodeMs) || baseTimecodeMs <= 0) return;
    let i = 0;
    while (i + 10 < chunk.length) {
        // Cluster ID: 0x1F 0x43 0xB6 0x75
        if (chunk[i] === 0x1F && chunk[i + 1] === 0x43 && chunk[i + 2] === 0xB6 && chunk[i + 3] === 0x75) {
            const cSize = readEbmlVint(chunk, i + 4, true);
            if (!cSize) {
                i++;
                continue;
            }
            const bodyStart = i + 4 + cSize.len;
            // Timecode element (0xE7) is normally the first child element inside Cluster.
            let p = bodyStart;
            const scanEnd = Math.min(chunk.length, bodyStart + 64);
            while (p + 3 < scanEnd) {
                const elemId = readEbmlVint(chunk, p, false);
                if (!elemId) break;
                const elemSize = readEbmlVint(chunk, p + elemId.len, true);
                if (!elemSize) break;
                const dataPos = p + elemId.len + elemSize.len;
                if (elemId.value === 0xE7 && elemSize.value >= 1 && elemSize.value <= 8 && dataPos + elemSize.value <= chunk.length) {
                    let cur = 0n;
                    for (let k = 0; k < elemSize.value; k++) {
                        cur = (cur << 8n) | BigInt(chunk[dataPos + k]);
                    }
                    const next = cur > BigInt(Math.round(baseTimecodeMs)) ? cur - BigInt(Math.round(baseTimecodeMs)) : 0n;
                    for (let k = elemSize.value - 1; k >= 0; k--) {
                        chunk[dataPos + k] = Number((next >> BigInt((elemSize.value - 1 - k) * 8)) & 0xFFn);
                    }
                    break;
                }
                if (elemSize.value <= 0 || dataPos + elemSize.value > scanEnd) break;
                p = dataPos + elemSize.value;
            }
            i = bodyStart;
        } else {
            i++;
        }
    }
}

// ---------- Zero-CPU Relay SGOP -> Fragmented MP4 (fMP4) Remuxer ----------

interface GopSample {
    kind: 0 | 1; // 0 = video (H.264 Annex-B), 1 = audio (Opus)
    isKey: boolean;
    ptsUs: number;
    data: Buffer;
}

interface ParsedGop {
    video: GopSample[];
    audio: GopSample[];
}

function parseSgopBlob(buf: Buffer): ParsedGop | null {
    // Magic "SGOP" (4B) + version u8 (1B) + flags u8 (1B) + count u32LE (4B)
    if (buf.length < 10 || buf[0] !== 0x53 || buf[1] !== 0x47 || buf[2] !== 0x4F || buf[3] !== 0x50) {
        return null;
    }
    const count = buf.readUInt32LE(6);
    const video: GopSample[] = [];
    const audio: GopSample[] = [];
    let pos = 10;
    for (let i = 0; i < count; i++) {
        if (pos + 14 > buf.length) break;
        const rawKind = buf[pos];
        const flags = buf[pos + 1];
        const ptsUs = Number(buf.readBigUInt64LE(pos + 2));
        const len = buf.readUInt32LE(pos + 10);
        pos += 14;
        if (pos + len > buf.length) break;
        const data = buf.subarray(pos, pos + len);
        pos += len;
        if (rawKind === 0) {
            video.push({ kind: 0, isKey: (flags & 1) === 1, ptsUs, data });
        } else if (rawKind === 1) {
            audio.push({ kind: 1, isKey: true, ptsUs, data });
        }
    }
    return { video, audio };
}

function splitAnnexBNals(annexB: Buffer): Buffer[] {
    const nals: Buffer[] = [];
    let i = 0;
    const findStart = (from: number): { pos: number; scLen: number } | null => {
        for (let p = from; p + 3 <= annexB.length; p++) {
            if (annexB[p] === 0 && annexB[p + 1] === 0) {
                if (annexB[p + 2] === 1) return { pos: p, scLen: 3 };
                if (p + 4 <= annexB.length && annexB[p + 2] === 0 && annexB[p + 3] === 1) {
                    return { pos: p, scLen: 4 };
                }
            }
        }
        return null;
    };
    let cur = findStart(i);
    while (cur) {
        const nalStart = cur.pos + cur.scLen;
        const next = findStart(nalStart);
        const nalEnd = next ? next.pos : annexB.length;
        if (nalEnd > nalStart) {
            nals.push(annexB.subarray(nalStart, nalEnd));
        }
        cur = next;
    }
    return nals;
}

function annexBToAvcc(annexB: Buffer): { avcc: Buffer; sps: Buffer | null; pps: Buffer | null } {
    const nals = splitAnnexBNals(annexB);
    let sps: Buffer | null = null;
    let pps: Buffer | null = null;
    const outParts: Buffer[] = [];
    let total = 0;
    for (const nal of nals) {
        const nalType = nal[0] & 0x1F;
        if (nalType === 7 && !sps) sps = nal;
        else if (nalType === 8 && !pps) pps = nal;
        // Skip AUD (9) to keep mp4 lean; keep SPS/PPS/SEI/IDR/slices inside sample stream.
        if (nalType === 9) continue;
        const lenBuf = Buffer.allocUnsafe(4);
        lenBuf.writeUInt32BE(nal.length, 0);
        outParts.push(lenBuf, nal);
        total += 4 + nal.length;
    }
    return { avcc: Buffer.concat(outParts, total), sps, pps };
}

function mp4Box(type: string, ...payloads: Buffer[]): Buffer {
    let size = 8;
    for (const p of payloads) size += p.length;
    const head = Buffer.allocUnsafe(8);
    head.writeUInt32BE(size, 0);
    head.write(type, 4, 4, "ascii");
    return Buffer.concat([head, ...payloads], size);
}

function mp4FullBox(type: string, version: number, flags: number, ...payloads: Buffer[]): Buffer {
    const vf = Buffer.allocUnsafe(4);
    vf.writeUInt32BE(((version & 0xFF) << 24) | (flags & 0xFFFFFF), 0);
    return mp4Box(type, vf, ...payloads);
}

function buildFtyp(): Buffer {
    const body = Buffer.allocUnsafe(20);
    body.write("isom", 0, 4, "ascii");
    body.writeUInt32BE(512, 4);
    body.write("isom", 8, 4, "ascii");
    body.write("iso5", 12, 4, "ascii");
    body.write("avc1", 16, 4, "ascii");
    return mp4Box("ftyp", body);
}

function buildMvhd(timescale: number, nextTrackId: number): Buffer {
    const b = Buffer.alloc(96);
    b.writeUInt32BE(timescale, 8); // timescale
    b.writeUInt32BE(0, 12); // duration (fragmented)
    b.writeUInt32BE(0x00010000, 16); // rate 1.0
    b.writeUInt16BE(0x0100, 20); // volume 1.0
    // unity matrix at offset 32 (36 bytes)
    b.writeUInt32BE(0x00010000, 32);
    b.writeUInt32BE(0x00010000, 48);
    b.writeUInt32BE(0x40000000, 64);
    b.writeUInt32BE(nextTrackId, 92);
    return mp4FullBox("mvhd", 0, 0, b);
}

function buildAvcC(sps: Buffer, pps: Buffer): Buffer {
    const head = Buffer.from([
        1, // configurationVersion
        sps.length > 1 ? sps[1] : 0x4D, // AVCProfileIndication
        sps.length > 2 ? sps[2] : 0x00, // profile_compatibility
        sps.length > 3 ? sps[3] : 0x32, // AVCLevelIndication
        0xFF, // lengthSizeMinusOne = 3 (4 bytes)
        0xE1 // numOfSequenceParameterSets = 1
    ]);
    const spsLen = Buffer.allocUnsafe(2);
    spsLen.writeUInt16BE(sps.length, 0);
    const numPps = Buffer.from([1]);
    const ppsLen = Buffer.allocUnsafe(2);
    ppsLen.writeUInt16BE(pps.length, 0);
    return mp4Box("avcC", head, spsLen, sps, numPps, ppsLen, pps);
}

function buildVideoTrack(trackId: number, width: number, height: number, sps: Buffer, pps: Buffer): Buffer {
    const tkhd = Buffer.alloc(80);
    tkhd.writeUInt32BE(trackId, 8);
    tkhd.writeUInt32BE(0x00010000, 36);
    tkhd.writeUInt32BE(0x00010000, 52);
    tkhd.writeUInt32BE(0x40000000, 68);
    tkhd.writeUInt32BE((width << 16) >>> 0, 72);
    tkhd.writeUInt32BE((height << 16) >>> 0, 76);

    const mdhd = Buffer.alloc(20);
    mdhd.writeUInt32BE(90_000, 8); // 90kHz video timescale

    const hdlr = Buffer.alloc(33);
    hdlr.write("vide", 4, 4, "ascii");
    hdlr.write("VideoHandler\0", 20, "ascii");

    const vmhd = Buffer.alloc(8);
    const dref = mp4FullBox("dref", 0, 0, Buffer.from([0, 0, 0, 1]), mp4FullBox("url ", 0, 1));
    const dinf = mp4Box("dinf", dref);

    const avc1Body = Buffer.alloc(78);
    avc1Body.writeUInt16BE(1, 6); // data_reference_index
    avc1Body.writeUInt16BE(width, 24);
    avc1Body.writeUInt16BE(height, 26);
    avc1Body.writeUInt32BE(0x00480000, 28); // horizresolution 72 dpi
    avc1Body.writeUInt32BE(0x00480000, 32); // vertresolution 72 dpi
    avc1Body.writeUInt16BE(1, 40); // frame_count
    avc1Body.writeUInt16BE(0x0018, 74); // depth
    avc1Body.writeInt16BE(-1, 76); // pre_defined

    const avc1 = mp4Box("avc1", avc1Body, buildAvcC(sps, pps));
    const stsd = mp4FullBox("stsd", 0, 0, Buffer.from([0, 0, 0, 1]), avc1);
    const stts = mp4FullBox("stts", 0, 0, Buffer.alloc(4));
    const stsc = mp4FullBox("stsc", 0, 0, Buffer.alloc(4));
    const stsz = mp4FullBox("stsz", 0, 0, Buffer.alloc(8));
    const stco = mp4FullBox("stco", 0, 0, Buffer.alloc(4));
    const stbl = mp4Box("stbl", stsd, stts, stsc, stsz, stco);
    const minf = mp4Box("minf", mp4FullBox("vmhd", 0, 1, vmhd), dinf, stbl);
    const mdia = mp4Box("mdia", mp4FullBox("mdhd", 0, 0, mdhd), mp4FullBox("hdlr", 0, 0, hdlr), minf);
    return mp4Box("trak", mp4FullBox("tkhd", 0, 3, tkhd), mdia);
}

function buildAudioTrack(trackId: number, channels = 2, sampleRate = 48_000): Buffer {
    const tkhd = Buffer.alloc(80);
    tkhd.writeUInt32BE(trackId, 8);
    tkhd.writeUInt16BE(0x0100, 32); // volume 1.0
    tkhd.writeUInt32BE(0x00010000, 36);
    tkhd.writeUInt32BE(0x00010000, 52);
    tkhd.writeUInt32BE(0x40000000, 68);

    const mdhd = Buffer.alloc(20);
    mdhd.writeUInt32BE(sampleRate, 8);

    const hdlr = Buffer.alloc(33);
    hdlr.write("soun", 4, 4, "ascii");
    hdlr.write("SoundHandler\0", 20, "ascii");

    const smhd = Buffer.alloc(4);
    const dref = mp4FullBox("dref", 0, 0, Buffer.from([0, 0, 0, 1]), mp4FullBox("url ", 0, 1));
    const dinf = mp4Box("dinf", dref);

    const opusBody = Buffer.alloc(28);
    opusBody.writeUInt16BE(1, 6); // data_reference_index
    opusBody.writeUInt16BE(channels, 16);
    opusBody.writeUInt16BE(16, 18); // samplesize
    opusBody.writeUInt32BE((sampleRate << 16) >>> 0, 24);

    const dOps = Buffer.alloc(11);
    dOps[0] = 0; // version
    dOps[1] = channels;
    dOps.writeUInt16BE(312, 2); // pre-skip
    dOps.writeUInt32BE(sampleRate, 4);
    dOps.writeUInt16BE(0, 8); // output gain
    dOps[10] = 0; // channel mapping family

    const opus = mp4Box("Opus", opusBody, mp4Box("dOps", dOps));
    const stsd = mp4FullBox("stsd", 0, 0, Buffer.from([0, 0, 0, 1]), opus);
    const stts = mp4FullBox("stts", 0, 0, Buffer.alloc(4));
    const stsc = mp4FullBox("stsc", 0, 0, Buffer.alloc(4));
    const stsz = mp4FullBox("stsz", 0, 0, Buffer.alloc(8));
    const stco = mp4FullBox("stco", 0, 0, Buffer.alloc(4));
    const stbl = mp4Box("stbl", stsd, stts, stsc, stsz, stco);
    const minf = mp4Box("minf", mp4FullBox("smhd", 0, 0, smhd), dinf, stbl);
    const mdia = mp4Box("mdia", mp4FullBox("mdhd", 0, 0, mdhd), mp4FullBox("hdlr", 0, 0, hdlr), minf);
    return mp4Box("trak", mp4FullBox("tkhd", 0, 3, tkhd), mdia);
}

function buildTrex(trackId: number): Buffer {
    const b = Buffer.alloc(20);
    b.writeUInt32BE(trackId, 0);
    b.writeUInt32BE(1, 4); // default_sample_description_index
    return mp4FullBox("trex", 0, 0, b);
}

function buildMoov(sps: Buffer, pps: Buffer, width: number, height: number, hasAudio: boolean): Buffer {
    const tracks: Buffer[] = [buildVideoTrack(1, width, height, sps, pps)];
    const trexes: Buffer[] = [buildTrex(1)];
    if (hasAudio) {
        tracks.push(buildAudioTrack(2, 2, 48_000));
        trexes.push(buildTrex(2));
    }
    return mp4Box("moov", buildMvhd(1000, hasAudio ? 3 : 2), ...tracks, mp4Box("mvex", ...trexes));
}

function buildFragment(
    seq: number,
    videoSamples: Array<{ avcc: Buffer; isKey: boolean; duration90k: number }>,
    videoBaseDts90k: bigint,
    audioSamples: Array<{ data: Buffer; duration48k: number }>,
    audioBaseDts48k: bigint
): Buffer {
    const mfhdBuf = Buffer.allocUnsafe(4);
    mfhdBuf.writeUInt32BE(seq, 0);
    const mfhd = mp4FullBox("mfhd", 0, 0, mfhdBuf);

    // Video traf
    const vTfhd = Buffer.allocUnsafe(4);
    vTfhd.writeUInt32BE(1, 0);
    const vTfdt = Buffer.allocUnsafe(8);
    vTfdt.writeBigUInt64BE(videoBaseDts90k, 0);
    const vTrunFlags = 0x000001 | 0x000100 | 0x000200 | 0x000400; // data_offset | duration | size | flags
    const vTrunBody = Buffer.allocUnsafe(8 + videoSamples.length * 12);
    vTrunBody.writeUInt32BE(videoSamples.length, 0);
    // data_offset patched after moof size is computed
    let vOff = 8;
    for (const s of videoSamples) {
        vTrunBody.writeUInt32BE(s.duration90k, vOff);
        vTrunBody.writeUInt32BE(s.avcc.length, vOff + 4);
        vTrunBody.writeUInt32BE(s.isKey ? 0x02000000 : 0x01010000, vOff + 8);
        vOff += 12;
    }
    const vTrun = mp4FullBox("trun", 0, vTrunFlags, vTrunBody);
    const vTraf = mp4Box("traf", mp4FullBox("tfhd", 0, 0x020000, vTfhd), mp4FullBox("tfdt", 1, 0, vTfdt), vTrun);

    const trafs: Buffer[] = [vTraf];
    let aTrunBodyRef: Buffer | null = null;
    if (audioSamples.length > 0) {
        const aTfhd = Buffer.allocUnsafe(4);
        aTfhd.writeUInt32BE(2, 0);
        const aTfdt = Buffer.allocUnsafe(8);
        aTfdt.writeBigUInt64BE(audioBaseDts48k, 0);
        const aTrunFlags = 0x000001 | 0x000100 | 0x000200; // data_offset | duration | size
        aTrunBodyRef = Buffer.allocUnsafe(8 + audioSamples.length * 8);
        aTrunBodyRef.writeUInt32BE(audioSamples.length, 0);
        let aOff = 8;
        for (const s of audioSamples) {
            aTrunBodyRef.writeUInt32BE(s.duration48k, aOff);
            aTrunBodyRef.writeUInt32BE(s.data.length, aOff + 4);
            aOff += 8;
        }
        const aTrun = mp4FullBox("trun", 0, aTrunFlags, aTrunBodyRef);
        trafs.push(mp4Box("traf", mp4FullBox("tfhd", 0, 0x020000, aTfhd), mp4FullBox("tfdt", 1, 0, aTfdt), aTrun));
    }

    const moof = mp4Box("moof", mfhd, ...trafs);
    const videoDataBytes = videoSamples.reduce((acc, s) => acc + s.avcc.length, 0);
    // Exact offset math: moof(8) + mfhd(16) + vTraf(8) + tfhd(16) + tfdt(20) + trunHdr(12) + sampleCount(4) = 84
    moof.writeInt32BE(moof.length + 8, 8 + mfhd.length + 8 + 16 + 20 + 12 + 4);
    if (aTrunBodyRef) {
        const aDataOffsetPos = 8 + mfhd.length + vTraf.length + 8 + 16 + 20 + 12 + 4;
        moof.writeInt32BE(moof.length + 8 + videoDataBytes, aDataOffsetPos);
    }

    const mdatPayloads = [...videoSamples.map(s => s.avcc), ...audioSamples.map(s => s.data)];
    const mdat = mp4Box("mdat", ...mdatPayloads);
    return Buffer.concat([moof, mdat]);
}

function defaultClipsDir(): string {
    const home = os.homedir();
    const videos = path.join(home, "Videos");
    return path.join(fs.existsSync(videos) ? videos : path.join(home, "Downloads"), "ScreenShareEnhanced");
}

function buildOutputFilename(hostName: string, ext: "mp4" | "webm"): string {
    const safeHost = sanitizeFileSegment(hostName);
    const d = new Date();
    const pad = (n: number) => String(n).padStart(2, "0");
    const stamp = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}_${pad(d.getHours())}-${pad(d.getMinutes())}-${pad(d.getSeconds())}`;
    return `Clip_${safeHost}_${stamp}.${ext}`;
}

export function getClipOutputDir(preferredVideosDir?: string): string {
    const base = preferredVideosDir && preferredVideosDir.trim()
        ? path.join(preferredVideosDir, "ScreenShareEnhanced")
        : defaultClipsDir();
    fs.mkdirSync(base, { recursive: true });
    return base;
}

async function readPartBuffer(sess: ClipDiskSession | undefined, part: ClipSavePart): Promise<Buffer | null> {
    if (part.kind === "ram") {
        const d = part.data;
        return Buffer.from(d.buffer, d.byteOffset, d.byteLength);
    }
    const entry = sess?.chunks.get(Math.floor(Number(part.chunkId)));
    if (!entry) return null;
    try {
        return await fs.promises.readFile(entry.file);
    } catch {
        return null;
    }
}

async function writeAll(fh: fs.promises.FileHandle, buf: Buffer): Promise<void> {
    let off = 0;
    while (off < buf.length) {
        const { bytesWritten } = await fh.write(buf, off, buf.length - off);
        if (bytesWritten <= 0) throw new Error("short_write");
        off += bytesWritten;
    }
}

/**
 * Streams clip parts chronologically (oldest disk segments -> newest RAM segments) directly to disk
 * inside `<Videos>/ScreenShareEnhanced/Clip_<host>_<timestamp>.<ext>` using atomic temp->rename.
 */
export async function saveAssembledClip(payload: ClipSavePayload, preferredVideosDir?: string): Promise<ClipSaveResult> {
    const sessionId = sanitizeSessionId(payload.sessionId);
    const sess = sessionId ? sessions.get(sessionId) : undefined;
    if (!Array.isArray(payload.parts) || payload.parts.length === 0 || payload.parts.length > MAX_SAVE_PARTS) {
        return { ok: false, error: "invalid_parts" };
    }
    if (payload.initBytes && payload.initBytes.byteLength > MAX_INIT_BYTES) {
        return { ok: false, error: "init_too_large" };
    }

    const format = payload.format === "sgop-mp4" ? "sgop-mp4" : "webm-clusters";
    const ext: "mp4" | "webm" = format === "sgop-mp4" ? "mp4" : "webm";
    let outDir: string;
    try {
        outDir = getClipOutputDir(preferredVideosDir);
    } catch (err: any) {
        return { ok: false, error: err?.message || "mkdir_failed" };
    }

    const outPath = path.join(outDir, buildOutputFilename(payload.hostName, ext));
    const tmpPath = `${outPath}.part`;

    if (sess) sess.activeSaves++;
    let totalBytes = 0;
    let fh: fs.promises.FileHandle | null = null;
    try {
        fh = await fs.promises.open(tmpPath, "w");

        if (format === "webm-clusters") {
            if (!payload.initBytes || payload.initBytes.byteLength === 0) {
                throw new Error("missing_webm_init");
            }
            const initBuf = Buffer.from(payload.initBytes.buffer, payload.initBytes.byteOffset, payload.initBytes.byteLength);
            await writeAll(fh, initBuf);
            totalBytes += initBuf.length;

            const baseMs = Number(payload.baseTimecodeMs || 0);
            for (const part of payload.parts) {
                const raw = await readPartBuffer(sess, part);
                if (!raw || raw.length === 0) continue;
                const copy = part.kind === "disk" ? raw : Buffer.from(raw);
                if (baseMs > 0) patchWebmClustersTimecode(copy, baseMs);
                await writeAll(fh, copy);
                totalBytes += copy.length;
            }
            if (totalBytes <= initBuf.length) {
                throw new Error("empty_webm_body");
            }
        } else {
            // Zero-CPU Relay SGOP -> Fragmented MP4
            // Pre-scan for any Opus audio packet so a silent first GOP never drops audio for the entire clip.
            let anyAudio = false;
            for (const part of payload.parts) {
                const raw = await readPartBuffer(sess, part);
                if (!raw) continue;
                const gop = parseSgopBlob(raw);
                if (gop && gop.audio.length > 0) {
                    anyAudio = true;
                    break;
                }
            }

            let sps: Buffer | null = null;
            let pps: Buffer | null = null;
            let hasAudio = anyAudio;
            let firstVideoPtsUs: number | null = null;
            let firstAudioPtsUs: number | null = null;
            let wroteHeader = false;
            let seq = 1;
            let lastVideoDts90k = 0n;
            let lastAudioDts48k = 0n;

            for (const part of payload.parts) {
                const raw = await readPartBuffer(sess, part);
                if (!raw) continue;
                const gop = parseSgopBlob(raw);
                if (!gop || gop.video.length === 0) continue;

                const avccSamples: Array<{ avcc: Buffer; isKey: boolean; duration90k: number; ptsUs: number }> = [];
                for (const vs of gop.video) {
                    const conv = annexBToAvcc(vs.data);
                    if (conv.sps && !sps) sps = conv.sps;
                    if (conv.pps && !pps) pps = conv.pps;
                    if (conv.avcc.length > 0) {
                        avccSamples.push({ avcc: conv.avcc, isKey: vs.isKey, duration90k: 1500, ptsUs: vs.ptsUs });
                    }
                }
                if (avccSamples.length === 0) continue;

                if (!wroteHeader) {
                    if (!sps || !pps) continue; // Wait until first IDR carrying SPS/PPS
                    firstVideoPtsUs = avccSamples[0].ptsUs;
                    firstAudioPtsUs = gop.audio.length > 0 ? gop.audio[0].ptsUs : firstVideoPtsUs;
                    const ftyp = buildFtyp();
                    const w = Math.max(16, Math.round(payload.videoWidth || 1920));
                    const h = Math.max(16, Math.round(payload.videoHeight || 1080));
                    const moov = buildMoov(sps, pps, w, h, hasAudio);
                    await writeAll(fh, ftyp);
                    await writeAll(fh, moov);
                    totalBytes += ftyp.length + moov.length;
                    wroteHeader = true;
                }

                // Compute exact 90kHz durations from PTS deltas
                for (let i = 0; i < avccSamples.length; i++) {
                    if (i + 1 < avccSamples.length) {
                        const dtUs = Math.max(1000, Math.min(250_000, avccSamples[i + 1].ptsUs - avccSamples[i].ptsUs));
                        avccSamples[i].duration90k = Math.max(1, Math.round((dtUs * 90_000) / 1_000_000));
                    } else if (i > 0) {
                        avccSamples[i].duration90k = avccSamples[i - 1].duration90k;
                    }
                }

                const relVUs = Math.max(0, avccSamples[0].ptsUs - (firstVideoPtsUs ?? avccSamples[0].ptsUs));
                const vBaseDts = BigInt(Math.max(Number(lastVideoDts90k), Math.round((relVUs * 90_000) / 1_000_000)));
                lastVideoDts90k = vBaseDts + BigInt(avccSamples.reduce((a, s) => a + s.duration90k, 0));

                const aSamples: Array<{ data: Buffer; duration48k: number }> = [];
                let aBaseDts = lastAudioDts48k;
                if (hasAudio && gop.audio.length > 0) {
                    if (firstAudioPtsUs === null) firstAudioPtsUs = gop.audio[0].ptsUs;
                    const relAUs = Math.max(0, gop.audio[0].ptsUs - firstAudioPtsUs);
                    aBaseDts = BigInt(Math.max(Number(lastAudioDts48k), Math.round((relAUs * 48_000) / 1_000_000)));
                    for (let i = 0; i < gop.audio.length; i++) {
                        let dur = 960; // standard 20ms Opus frame @ 48kHz
                        if (i + 1 < gop.audio.length) {
                            const dtUs = Math.max(2500, Math.min(120_000, gop.audio[i + 1].ptsUs - gop.audio[i].ptsUs));
                            dur = Math.max(120, Math.round((dtUs * 48_000) / 1_000_000));
                        }
                        aSamples.push({ data: gop.audio[i].data, duration48k: dur });
                    }
                    lastAudioDts48k = aBaseDts + BigInt(aSamples.reduce((a, s) => a + s.duration48k, 0));
                }

                const frag = buildFragment(seq++, avccSamples, vBaseDts, aSamples, aBaseDts);
                await writeAll(fh, frag);
                totalBytes += frag.length;
            }

            if (!wroteHeader) {
                throw new Error("no_keyframe_with_sps_pps");
            }
        }

        await fh.close();
        fh = null;
        fs.renameSync(tmpPath, outPath);
        return { ok: true, path: outPath, sizeBytes: totalBytes };
    } catch (err: any) {
        if (fh) {
            try { await fh.close(); } catch {}
        }
        try { fs.unlinkSync(tmpPath); } catch {}
        return { ok: false, error: err?.message || "save_failed" };
    } finally {
        if (sess) {
            sess.activeSaves = Math.max(0, sess.activeSaves - 1);
            if (sess.activeSaves === 0 && sess.pendingCleanup) {
                cleanupClipSession(sess.sessionId);
            }
        }
    }
}
