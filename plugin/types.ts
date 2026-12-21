export type ShareProfileId = "auto" | "game" | "text" | "cinema" | "saver";

export type VideoCodecFamily = "AV1" | "H265" | "VP9" | "H264";

export interface ShareProfile {
    id: ShareProfileId;
    label: string;
    subtitle: string;
    width: number;
    height: number;
    fps: number;
    maxBitrateBps: number;
    minBitrateBps: number;
    opusBitrateBps: number;
    contentHint: "motion" | "detail";
    degradationPreference: "maintain-framerate" | "maintain-resolution" | "balanced";
}

export interface NativeCaptureSource {
    id: string;
    kind: "screen" | "window";
    title: string;
    pid: number;
    width: number;
    height: number;
    x: number;
    y: number;
    isPrimary: boolean;
    hwnd: number;
    processName?: string | null;
    refreshHz?: number;
    thumbnailDataUrl?: string;
    appIconDataUrl?: string;
    electronSourceId?: string;
}

export type AudioTarget =
    | { mode: "includeProcessTree"; pid: number }
    | { mode: "excludeProcessTree"; pid: number }
    | { mode: "systemLoopback" };

export interface AudioStatus {
    running: boolean;
    backend: string;
    mode: string;
    targetPid: number;
    sampleRate: number;
    channels: number;
    processLoopbackSupported: boolean;
    lastError?: string | null;
}

export interface SystemCapabilities {
    os: string;
    arch: string;
    osBuild: number;
    processLoopbackSupported: boolean;
    cpuCores: number;
    displays: number;
    cloudflaredInstalled: boolean;
    cloudflaredPath?: string | null;
    captureChain: string[];
    encoderChain: string[];
    lanIp?: string | null;
}

export interface RoomInfo {
    roomId: string;
    joinToken: string;
    hostToken: string;
    previewToken?: string;
    hostName: string;
    profile: string;
    sourceTitle: string;
    localWsUrl: string;
    lanWsUrl?: string | null;
    publicWsUrl?: string | null;
    watchUrl: string;
    viewerCount: number;
    createdAtMs: number;
}

export interface StreamStats {
    codec: string;
    encoder?: string;
    qualityLimit?: string;
    width: number;
    height: number;
    fps: number;
    mbps: number;
    rttMs: number;
    packetsLost: number;
    viewers: number;
    viewerNames?: string[];
    linkType: "P2P Directo" | "Relay TURN" | "Conectando";
    audioMode: string;
}

export interface DaemonSessionInfo {
    controlPort: number;
    mediaPort: number;
    token: string;
    discordPid: number;
    version: string;
}
