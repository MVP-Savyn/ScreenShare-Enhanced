/**
 * Streams raw 48 kHz stereo float32 PCM from the native Rust WASAPI per-process loopback
 * daemon (/api/audio/ws) into a clean WebRTC MediaStreamTrack via AudioWorklet.
 * Zero Discord echo when sharing full screen (ExcludeProcessTree), isolated game/app audio
 * when sharing a specific window (IncludeProcessTree).
 */

const WORKLET_PROCESSOR_SRC = `
class PcmRingProcessor extends AudioWorkletProcessor {
    constructor() {
        super();
        this.capacity = 48000 * 2; // 1 second stereo ring buffer
        this.bufL = new Float32Array(this.capacity);
        this.bufR = new Float32Array(this.capacity);
        this.writeIdx = 0;
        this.readIdx = 0;
        this.available = 0;
        this.port.onmessage = (ev) => {
            const samples = new Float32Array(ev.data);
            const frames = samples.length >> 1;
            for (let i = 0; i < frames; i++) {
                this.bufL[this.writeIdx] = samples[i * 2];
                this.bufR[this.writeIdx] = samples[i * 2 + 1];
                this.writeIdx = (this.writeIdx + 1) % this.capacity;
                if (this.available < this.capacity) {
                    this.available++;
                } else {
                    this.readIdx = (this.readIdx + 1) % this.capacity;
                }
            }
        };
    }

    process(_inputs, outputs) {
        const out = outputs[0];
        if (!out || out.length === 0) return true;
        const left = out[0];
        const right = out.length > 1 ? out[1] : out[0];
        const n = left.length;
        for (let i = 0; i < n; i++) {
            if (this.available > 0) {
                left[i] = this.bufL[this.readIdx];
                right[i] = this.bufR[this.readIdx];
                this.readIdx = (this.readIdx + 1) % this.capacity;
                this.available--;
            } else {
                left[i] = 0;
                right[i] = 0;
            }
        }
        return true;
    }
}
registerProcessor("ss-pcm-ring", PcmRingProcessor);
`;

export interface WasapiTrackHandle {
    track: MediaStreamTrack;
    close(): void;
}

export async function createWasapiAudioTrack(
    controlPort: number,
    token: string
): Promise<WasapiTrackHandle> {
    const AudioCtx = window.AudioContext || (window as any).webkitAudioContext;
    const ctx = new AudioCtx({ sampleRate: 48000, latencyHint: "interactive" });
    if (ctx.state === "suspended") {
        await ctx.resume().catch(() => {});
    }

    const blob = new Blob([WORKLET_PROCESSOR_SRC], { type: "application/javascript" });
    const workletUrl = URL.createObjectURL(blob);
    await ctx.audioWorklet.addModule(workletUrl);
    URL.revokeObjectURL(workletUrl);

    const node = new AudioWorkletNode(ctx, "ss-pcm-ring", {
        numberOfInputs: 0,
        numberOfOutputs: 1,
        outputChannelCount: [2]
    });
    const dest = ctx.createMediaStreamDestination();
    node.connect(dest);

    const wsUrl = `ws://127.0.0.1:${controlPort}/api/audio/ws?token=${encodeURIComponent(token)}`;
    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    let closed = false;
    ws.onmessage = ev => {
        if (closed) return;
        if (ev.data instanceof ArrayBuffer && ev.data.byteLength > 0) {
            try {
                node.port.postMessage(ev.data, [ev.data]);
            } catch {}
        }
    };

    const track = dest.stream.getAudioTracks()[0];
    return {
        track,
        close() {
            if (closed) return;
            closed = true;
            ws.onmessage = null;
            try { ws.close(); } catch {}
            try { node.port.onmessage = null; node.disconnect(); } catch {}
            try { track.stop(); } catch {}
            try { ctx.close(); } catch {}
        }
    };
}
