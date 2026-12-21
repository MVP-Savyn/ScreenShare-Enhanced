import type { ShareProfile, StreamStats } from "../types.ts";
import { applyCodecPreference, prioritizeCodecInSdp, selectCommonCodec, tuneOpusStereoSdp, tuneVideoBitrateSdp } from "./sdp.ts";

export interface HostSessionOptions {
    stream: MediaStream;
    profile: ShareProfile;
    wsUrl: string;
    roomId: string;
    hostToken: string;
    iceServers: RTCIceServer[];
    iceTransportPolicy?: RTCIceTransportPolicy;
    audioModeLabel: string;
    onStats?: (stats: StreamStats) => void;
    onStatus?: (status: string) => void;
    onClosed?: (reason?: string) => void;
}

interface ViewerPeer {
    id: string;
    name: string;
    pc: RTCPeerConnection;
    codecs: string[];
    pendingCandidates: RTCIceCandidateInit[];
    prevBytes: number;
    prevFrames: number;
    prevTs: number;
}

export class ScreenShareHostSession {
    private ws: WebSocket | null = null;
    private viewers = new Map<string, ViewerPeer>();
    private statsTimer: number | null = null;
    private statsInFlight = false;
    private pingTimer: number | null = null;
    private stopped = false;
    private profile: ShareProfile;

    constructor(private readonly opts: HostSessionOptions) {
        this.profile = opts.profile;
        this.applyTrackHints();
    }

    private applyTrackHints(): void {
        const videoTrack = this.opts.stream.getVideoTracks()[0];
        if (videoTrack) {
            try {
                if ("contentHint" in videoTrack) {
                    (videoTrack as any).contentHint = this.profile.contentHint;
                }
            } catch {}
        }
    }

    public start(): void {
        this.opts.onStatus?.("Conectando señalización P2P…");
        const url = `${this.opts.wsUrl}?room=${encodeURIComponent(this.opts.roomId)}&token=${encodeURIComponent(this.opts.hostToken)}&role=host&name=Host`;
        const ws = new WebSocket(url);
        this.ws = ws;

        ws.onopen = () => {
            this.opts.onStatus?.("En vivo • esperando espectadores");
            this.pingTimer = window.setInterval(() => {
                if (this.ws?.readyState === WebSocket.OPEN) {
                    this.ws.send(JSON.stringify({ type: "ping", ts: Date.now() }));
                }
            }, 15_000);
            this.startStatsLoop();
        };

        ws.onmessage = async ev => {
            if (this.stopped) return;
            try {
                const msg = JSON.parse(String(ev.data));
                await this.handleSignal(msg);
            } catch (err) {
                console.warn("[ScreenShareEnhanced] Error en señalización host:", err);
            }
        };

        ws.onclose = () => {
            if (!this.stopped) {
                this.opts.onStatus?.("Señalización desconectada");
            }
        };
    }

    private async handleSignal(msg: any): Promise<void> {
        switch (msg.type) {
            case "peer-joined": {
                const peer = msg.peer;
                if (peer && peer.role === "viewer" && peer.peerId) {
                    await this.connectViewer(peer.peerId, peer.name || "Espectador", peer.codecs || []);
                }
                break;
            }
            case "codec-caps": {
                const v = this.viewers.get(msg.from);
                if (v && Array.isArray(msg.codecs)) {
                    v.codecs = msg.codecs;
                }
                break;
            }
            case "answer": {
                const v = this.viewers.get(msg.from);
                if (v && msg.sdp) {
                    try {
                        await v.pc.setRemoteDescription(msg.sdp);
                        const queued = v.pendingCandidates.splice(0, v.pendingCandidates.length);
                        for (const c of queued) {
                            await v.pc.addIceCandidate(c).catch(() => {});
                        }
                    } catch (err) {
                        console.warn("[ScreenShareEnhanced] Error aplicando answer:", err);
                    }
                }
                break;
            }
            case "ice-candidate": {
                const v = this.viewers.get(msg.from);
                if (v && msg.candidate) {
                    if (v.pc.remoteDescription && v.pc.remoteDescription.type) {
                        await v.pc.addIceCandidate(msg.candidate).catch(() => {});
                    } else {
                        v.pendingCandidates.push(msg.candidate);
                    }
                }
                break;
            }
            case "peer-left": {
                this.removeViewer(msg.peerId);
                break;
            }
            case "room-closed": {
                this.stop();
                this.opts.onClosed?.(msg.reason);
                break;
            }
        }
    }

    private async connectViewer(peerId: string, name: string, codecs: string[]): Promise<void> {
        this.removeViewer(peerId);
        const pc = new RTCPeerConnection({
            iceServers: this.opts.iceServers,
            iceTransportPolicy: this.opts.iceTransportPolicy || "all"
        });
        const peer: ViewerPeer = {
            id: peerId,
            name,
            pc,
            codecs,
            pendingCandidates: [],
            prevBytes: 0,
            prevFrames: 0,
            prevTs: 0
        };
        this.viewers.set(peerId, peer);

        for (const track of this.opts.stream.getTracks()) {
            pc.addTrack(track, this.opts.stream);
        }

        // Apply best common codec (guaranteed H.264 floor) & bitrate/FPS profile
        const allCodecLists = Array.from(this.viewers.values()).map(v => v.codecs);
        const chosenCodec = selectCommonCodec(allCodecLists);
        for (const t of pc.getTransceivers()) {
            if (t.sender?.track?.kind === "video") {
                applyCodecPreference(t, chosenCodec);
                try {
                    const params = t.sender.getParameters();
                    if (!params.encodings || params.encodings.length === 0) {
                        params.encodings = [{}];
                    }
                    params.encodings[0].maxBitrate = this.profile.maxBitrateBps;
                    params.encodings[0].maxFramerate = this.profile.fps;
                    (params.encodings[0] as any).scaleResolutionDownBy = 1.0;
                    (params.encodings[0] as any).priority = "high";
                    (params.encodings[0] as any).networkPriority = "high";
                    (params as any).degradationPreference = this.profile.degradationPreference;
                    await t.sender.setParameters(params);
                } catch {}
            }
        }

        pc.onicecandidate = ev => {
            if (ev.candidate && this.ws?.readyState === WebSocket.OPEN) {
                this.ws.send(JSON.stringify({
                    type: "ice-candidate",
                    to: peerId,
                    candidate: ev.candidate
                }));
            }
        };

        pc.onconnectionstatechange = () => {
            if (pc.connectionState === "failed" || pc.connectionState === "closed") {
                console.warn("[ScreenShareEnhanced] Peer cerrado/fallido:", peerId, pc.connectionState);
                this.removeViewer(peerId);
            }
        };

        pc.oniceconnectionstatechange = () => {
            if (pc.iceConnectionState === "connected" || pc.iceConnectionState === "completed") {
                this.opts.onStatus?.(`En vivo • ${this.viewers.size} espectador(es)`);
            } else if (pc.iceConnectionState === "failed") {
                console.warn("[ScreenShareEnhanced] ICE falló para peer:", peerId);
            }
        };

        const offer = await pc.createOffer();
        let applied = false;
        try {
            let tunedSdp = prioritizeCodecInSdp(offer.sdp || "", chosenCodec);
            tunedSdp = tuneOpusStereoSdp(tunedSdp, this.profile.opusBitrateBps);
            tunedSdp = tuneVideoBitrateSdp(tunedSdp, this.profile.minBitrateBps, this.profile.maxBitrateBps);
            await pc.setLocalDescription({ type: offer.type, sdp: tunedSdp });
            applied = true;
        } catch (err) {
            console.warn("[ScreenShareEnhanced] SDP tuning rechazado, usando SDP Opus/nativo:", err);
        }
        if (!applied) {
            try {
                const opusOnly = tuneOpusStereoSdp(offer.sdp || "", this.profile.opusBitrateBps);
                await pc.setLocalDescription({ type: offer.type, sdp: opusOnly });
                applied = true;
            } catch {}
        }
        if (!applied) {
            await pc.setLocalDescription(offer);
        }

        if (this.ws?.readyState === WebSocket.OPEN) {
            this.ws.send(JSON.stringify({
                type: "offer",
                to: peerId,
                sdp: pc.localDescription
            }));
        }
        this.opts.onStatus?.(`En vivo • ${this.viewers.size} espectador(es)`);
    }

    private removeViewer(peerId: string): void {
        const v = this.viewers.get(peerId);
        if (!v) return;
        try { v.pc.close(); } catch {}
        this.viewers.delete(peerId);
        this.opts.onStatus?.(
            this.viewers.size > 0
                ? `En vivo • ${this.viewers.size} espectador(es)`
                : "En vivo • esperando espectadores"
        );
    }

    private startStatsLoop(): void {
        if (this.statsTimer !== null) window.clearInterval(this.statsTimer);
        this.statsTimer = window.setInterval(async () => {
            if (this.stopped || this.statsInFlight) return;
            this.statsInFlight = true;
            try {
            const first = this.viewers.values().next().value as ViewerPeer | undefined;
            if (!first) {
                this.opts.onStats?.({
                    codec: "—",
                    width: this.profile.width,
                    height: this.profile.height,
                    fps: this.profile.fps,
                    mbps: 0,
                    rttMs: 0,
                    packetsLost: 0,
                    viewers: 0,
                    linkType: "Conectando",
                    audioMode: this.opts.audioModeLabel
                });
                return;
            }
            try {
                const rep = await first.pc.getStats();
                const codecs: Record<string, string> = {};
                let codec = "H264";
                let encoder = "";
                let qualityLimit = "";
                let width = 0;
                let height = 0;
                let fps = 0;
                let mbps = 0;
                let rttMs = 0;
                let packetsLost = 0;
                let linkType: StreamStats["linkType"] = "P2P Directo";

                rep.forEach(s => {
                    if (s.type === "codec") codecs[s.id] = (s.mimeType || "").split("/")[1] || "H264";
                });
                rep.forEach(s => {
                    if (s.type === "outbound-rtp" && s.kind === "video") {
                        width = s.frameWidth || width;
                        height = s.frameHeight || height;
                        fps = s.framesPerSecond ? Math.round(s.framesPerSecond) : fps;
                        if (s.codecId && codecs[s.codecId]) codec = codecs[s.codecId];
                        if (typeof s.encoderImplementation === "string" && s.encoderImplementation) {
                            encoder = s.encoderImplementation;
                        }
                        if (typeof s.qualityLimitationReason === "string" && s.qualityLimitationReason && s.qualityLimitationReason !== "none") {
                            qualityLimit = s.qualityLimitationReason;
                        }
                        if (first.prevTs && s.timestamp > first.prevTs) {
                            const dt = (s.timestamp - first.prevTs) / 1000;
                            if (dt > 0) {
                                if (s.bytesSent != null) {
                                    mbps = ((s.bytesSent - first.prevBytes) * 8) / (dt * 1e6);
                                }
                                if (s.framesEncoded != null && first.prevFrames > 0) {
                                    fps = Math.round((s.framesEncoded - first.prevFrames) / dt);
                                }
                            }
                        }
                        if (fps === 0 && s.framesPerSecond) fps = Math.round(s.framesPerSecond);
                        first.prevBytes = s.bytesSent || 0;
                        first.prevFrames = s.framesEncoded || 0;
                        first.prevTs = s.timestamp || 0;
                    }
                    if (s.type === "remote-inbound-rtp" && s.kind === "video") {
                        packetsLost = s.packetsLost || 0;
                        if (s.roundTripTime != null) rttMs = Math.round(s.roundTripTime * 1000);
                    }
                    if (s.type === "candidate-pair" && s.state === "succeeded" && s.nominated) {
                        if (s.currentRoundTripTime != null) rttMs = Math.round(s.currentRoundTripTime * 1000);
                        const loc = rep.get(s.localCandidateId);
                        const rem = rep.get(s.remoteCandidateId);
                        if (loc?.candidateType === "relay" || rem?.candidateType === "relay") {
                            linkType = "Relay TURN";
                        }
                    }
                });

                this.opts.onStats?.({
                    codec,
                    encoder: encoder || undefined,
                    qualityLimit: qualityLimit || undefined,
                    width,
                    height,
                    fps,
                    mbps: Number(mbps.toFixed(2)),
                    rttMs,
                    packetsLost,
                    viewers: this.viewers.size,
                    linkType,
                    audioMode: this.opts.audioModeLabel
                });
            } catch {}
            } finally {
                this.statsInFlight = false;
            }
        }, 1000);
    }

    /**
     * Hot-swaps the live video capture track across ALL viewers without closing the room or dropping peers.
     * Used by the capture stall watchdog when games/emulators enter exclusive fullscreen or reset DXGI/WGC.
     */
    public async replaceVideoTrack(newTrack: MediaStreamTrack): Promise<void> {
        try {
            if ("contentHint" in newTrack) {
                (newTrack as any).contentHint = this.profile.contentHint;
            }
        } catch {}
        for (const v of this.viewers.values()) {
            for (const sender of v.pc.getSenders()) {
                if (sender.track?.kind === "video") {
                    try {
                        await sender.replaceTrack(newTrack);
                    } catch {}
                }
            }
        }
    }

    public async updateProfile(profile: ShareProfile): Promise<void> {
        this.profile = profile;
        this.applyTrackHints();
        for (const v of this.viewers.values()) {
            for (const t of v.pc.getTransceivers()) {
                if (t.sender?.track?.kind === "video") {
                    try {
                        const params = t.sender.getParameters();
                        if (!params.encodings?.length) params.encodings = [{}];
                        params.encodings[0].maxBitrate = profile.maxBitrateBps;
                        params.encodings[0].maxFramerate = profile.fps;
                        (params.encodings[0] as any).scaleResolutionDownBy = 1.0;
                        (params as any).degradationPreference = profile.degradationPreference;
                        await t.sender.setParameters(params);
                    } catch {}
                }
            }
        }
        if (this.ws?.readyState === WebSocket.OPEN) {
            this.ws.send(JSON.stringify({ type: "profile-changed", profile: profile.id }));
        }
    }

    public stop(): void {
        if (this.stopped) return;
        this.stopped = true;
        if (this.statsTimer !== null) {
            window.clearInterval(this.statsTimer);
            this.statsTimer = null;
        }
        if (this.pingTimer !== null) {
            window.clearInterval(this.pingTimer);
            this.pingTimer = null;
        }
        for (const v of this.viewers.values()) {
            try { v.pc.close(); } catch {}
        }
        this.viewers.clear();
        try { this.ws?.close(); } catch {}
        this.ws = null;
    }
}
