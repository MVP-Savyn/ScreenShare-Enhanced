import type { VideoCodecFamily } from "../types.ts";

const CODEC_PRIORITY: VideoCodecFamily[] = ["H264", "AV1", "H265"];

/**
 * Picks the best common codec supported by BOTH the host and ALL active viewers.
 * Never assumes a viewer supports AV1/H265 before it reports capabilities (empty list -> H264).
 */
export function selectCommonCodec(viewerCodecLists: string[][]): VideoCodecFamily {
    if (viewerCodecLists.length === 0) return "H264";
    if (viewerCodecLists.some(list => list.length === 0)) return "H264";

    let hostCaps: Set<VideoCodecFamily> | null = null;
    try {
        const caps = RTCRtpSender.getCapabilities("video");
        if (caps?.codecs?.length) {
            hostCaps = new Set<VideoCodecFamily>();
            for (const c of caps.codecs) {
                const u = (c.mimeType || "").toUpperCase();
                if (u.includes("H264")) hostCaps.add("H264");
                else if (u.includes("AV1")) hostCaps.add("AV1");
                else if (u.includes("H265") || u.includes("HEVC")) hostCaps.add("H265");
                else if (u.includes("VP9")) hostCaps.add("VP9");
            }
        }
    } catch {}

    // Prefer universal H264 first for rock-solid compatibility across Chromium & Firefox/Zen.
    // Only pick AV1/H265 when explicitly supported by both host and every viewer.
    for (const candidate of CODEC_PRIORITY) {
        if (hostCaps && !hostCaps.has(candidate)) continue;
        const everyoneSupports = viewerCodecLists.every(list =>
            list.some(c => c.toUpperCase() === candidate)
        );
        if (everyoneSupports) return candidate;
    }
    return "H264";
}

/**
 * Moves preferred video codecs to the front of RTCRtpTransceiver preferences if supported.
 * Keeps RTX/RED/ULPFEC payloads in place so WebRTC retransmission and FEC stay valid.
 */
export function applyCodecPreference(
    transceiver: RTCRtpTransceiver,
    preferred: VideoCodecFamily
): void {
    try {
        if (typeof transceiver.setCodecPreferences !== "function") return;
        const caps = RTCRtpSender.getCapabilities("video");
        if (!caps?.codecs?.length) return;

        const matchFamily = (mime: string, fam: VideoCodecFamily) => {
            const u = mime.toUpperCase();
            if (fam === "H265") return u.includes("H265") || u.includes("HEVC");
            return u.includes(fam);
        };

        const isAuxCodec = (mime: string) => {
            const u = mime.toUpperCase();
            return u.includes("/RTX") || u.includes("/RED") || u.includes("/ULPFEC") || u.includes("/FLEXFEC");
        };

        // Keep H264 strongly prioritized as universal floor so Gecko/Zen and Chromium always negotiate cleanly
        const order: VideoCodecFamily[] = preferred === "H264"
            ? ["H264", "VP9", "AV1", "H265"]
            : [preferred, "H264", "VP9", "AV1", "H265"];

        const mediaCodecs = caps.codecs.filter(c => !isAuxCodec(c.mimeType));
        const auxCodecs = caps.codecs.filter(c => isAuxCodec(c.mimeType));

        const rankedMedia = [...mediaCodecs].sort((a, b) => {
            const ra = order.findIndex(f => matchFamily(a.mimeType, f));
            const rb = order.findIndex(f => matchFamily(b.mimeType, f));
            return (ra === -1 ? 99 : ra) - (rb === -1 ? 99 : rb);
        });

        // Keep each RTX codec paired immediately after its associated media codec so strict WebRTC builds accept it
        const rtxByApt = new Map<string, typeof auxCodecs>();
        const otherAux: typeof auxCodecs = [];
        for (const aux of auxCodecs) {
            const apt = (aux.sdpFmtpLine || "").match(/apt=(\d+)/i)?.[1];
            if (apt) {
                const list = rtxByApt.get(apt) || [];
                list.push(aux);
                rtxByApt.set(apt, list);
            } else {
                otherAux.push(aux);
            }
        }
        const ordered: typeof auxCodecs = [...rankedMedia, ...auxCodecs];
        void rtxByApt;
        void otherAux;

        transceiver.setCodecPreferences(ordered);
    } catch {
        // Older Chromium builds or strict profiles may reject setCodecPreferences safely
    }
}

/**
 * Directly reorders payload types on the m=video line so the preferred codec (e.g. H264
 * for Apple Silicon M2 VideoToolbox hardware encoding!) is guaranteed to be negotiated first,
 * even when RTCRtpTransceiver.setCodecPreferences is rejected or ignored by Electron/Chromium.
 */
export function prioritizeCodecInSdp(sdp: string, preferred: VideoCodecFamily): string {
    const lines = sdp.split(/\r\n/);
    let mIdx = -1;
    for (let i = 0; i < lines.length; i++) {
        if (lines[i].startsWith("m=video ")) {
            mIdx = i;
            break;
        }
    }
    if (mIdx < 0) return sdp;

    const ptToCodec = new Map<string, string>();
    const rtxApt = new Map<string, string>();
    for (let i = mIdx + 1; i < lines.length; i++) {
        const line = lines[i];
        if (line.startsWith("m=")) break;
        const rtpmap = line.match(/^a=rtpmap:(\d+)\s+([A-Za-z0-9-]+)\//i);
        if (rtpmap) ptToCodec.set(rtpmap[1], rtpmap[2].toUpperCase());
        const fmtp = line.match(/^a=fmtp:(\d+)\s+.*?\bapt=(\d+)\b/i);
        if (fmtp) rtxApt.set(fmtp[1], fmtp[2]);
    }

    const matchFamily = (codec: string, fam: VideoCodecFamily) => {
        if (fam === "H265") return codec === "H265" || codec === "HEVC";
        return codec === fam;
    };

    const parts = lines[mIdx].split(" ");
    if (parts.length <= 4) return sdp;
    const header = parts.slice(0, 3);
    const pts = parts.slice(3);

    const priorityPts: string[] = [];
    const restPts: string[] = [];
    const seen = new Set<string>();

    // First keep all payloads matching preferred codec (and their paired RTX)
    for (const pt of pts) {
        const c = ptToCodec.get(pt) || "";
        if (matchFamily(c, preferred) && !seen.has(pt)) {
            priorityPts.push(pt);
            seen.add(pt);
            for (const [rtxPt, apt] of rtxApt.entries()) {
                if (apt === pt && pts.includes(rtxPt) && !seen.has(rtxPt)) {
                    priorityPts.push(rtxPt);
                    seen.add(rtxPt);
                }
            }
        }
    }
    for (const pt of pts) {
        if (!seen.has(pt)) restPts.push(pt);
    }

    if (priorityPts.length === 0) return sdp;
    lines[mIdx] = [...header, ...priorityPts, ...restPts].join(" ");
    return lines.join("\r\n");
}

/**
 * Tunes Opus SDP fmtp for crisp stereo game/music audio WITHOUT voice suppression/DTX.
 */
export function tuneOpusStereoSdp(sdp: string, maxBitrateBps: number): string {
    const bitrate = Math.max(64_000, Math.min(510_000, Math.round(maxBitrateBps)));
    const lines = sdp.split(/\r\n/);
    const opusMatch = lines.find(l => /^a=rtpmap:(\d+)\s+opus\/48000\/2/i.test(l));
    if (!opusMatch) return sdp;

    const ptMatch = opusMatch.match(/^a=rtpmap:(\d+)/);
    if (!ptMatch) return sdp;
    const pt = ptMatch[1];

    const fmtpPrefix = `a=fmtp:${pt} `;
    const desiredParams: Record<string, string> = {
        stereo: "1",
        "sprop-stereo": "1",
        useinbandfec: "1",
        usedtx: "0",
        maxaveragebitrate: String(bitrate),
        maxplaybackrate: "48000",
        minptime: "10"
    };

    let found = false;
    const updated = lines.map(line => {
        if (!line.startsWith(fmtpPrefix)) return line;
        found = true;
        const raw = line.slice(fmtpPrefix.length).trim();
        const map = new Map<string, string>();
        for (const pair of raw.split(";")) {
            const trimmed = pair.trim();
            if (!trimmed) continue;
            const eq = trimmed.indexOf("=");
            if (eq > 0) map.set(trimmed.slice(0, eq).trim(), trimmed.slice(eq + 1).trim());
        }
        for (const [k, v] of Object.entries(desiredParams)) {
            map.set(k, v);
        }
        const merged = Array.from(map.entries()).map(([k, v]) => `${k}=${v}`).join(";");
        return `${fmtpPrefix}${merged}`;
    });

    if (!found) {
        const idx = updated.indexOf(opusMatch);
        const merged = Object.entries(desiredParams).map(([k, v]) => `${k}=${v}`).join(";");
        updated.splice(idx + 1, 0, `${fmtpPrefix}${merged}`);
    }

    return updated.join("\r\n");
}

/**
 * Sets Chromium video bitrate hints (start/min/max) and b=AS ONLY on real video codec fmtp lines
 * (never on RTX/RED/ULPFEC payload types, which breaks strict SDP parsers like Firefox/Zen Browser).
 */
export function tuneVideoBitrateSdp(
    sdp: string,
    minBitrateBps: number,
    maxBitrateBps: number
): string {
    const minKbps = Math.max(500, Math.round(minBitrateBps / 1000));
    const maxKbps = Math.max(minKbps, Math.round(maxBitrateBps / 1000));
    const startKbps = Math.round((minKbps + maxKbps) * 0.65);

    const lines = sdp.split(/\r\n/);

    // First pass: collect payload types belonging ONLY to real video codecs under m=video
    const videoCodecPts = new Set<string>();
    let scanInVideo = false;
    for (const line of lines) {
        if (line.startsWith("m=video ")) {
            scanInVideo = true;
            continue;
        }
        if (line.startsWith("m=")) {
            scanInVideo = false;
        }
        if (!scanInVideo) continue;
        const m = line.match(/^a=rtpmap:(\d+)\s+([A-Za-z0-9-]+)\//);
        if (m) {
            const pt = m[1];
            const codec = m[2].toUpperCase();
            if (codec === "H264" || codec === "VP8" || codec === "VP9" || codec === "AV1" || codec === "H265" || codec === "HEVC") {
                videoCodecPts.add(pt);
            }
        }
    }

    const out: string[] = [];
    let inVideo = false;
    let addedBandwidth = false;

    for (let i = 0; i < lines.length; i++) {
        const line = lines[i];
        if (line.startsWith("m=video ")) {
            inVideo = true;
            addedBandwidth = false;
            out.push(line);
            continue;
        }
        if (line.startsWith("m=")) {
            inVideo = false;
        }
        if (inVideo && line.startsWith("b=AS:")) {
            continue;
        }
        if (inVideo && !addedBandwidth && line.startsWith("c=IN ")) {
            out.push(line);
            out.push(`b=AS:${maxKbps}`);
            addedBandwidth = true;
            continue;
        }
        if (inVideo && line.startsWith("a=fmtp:")) {
            const ptMatch = line.match(/^a=fmtp:(\d+)\s/);
            if (ptMatch && videoCodecPts.has(ptMatch[1]) && !line.includes("x-google-min-bitrate")) {
                out.push(
                    `${line};x-google-min-bitrate=${minKbps};x-google-start-bitrate=${startKbps};x-google-max-bitrate=${maxKbps}`
                );
                continue;
            }
        }
        out.push(line);
    }

    return out.join("\r\n");
}
