import type { ShareProfile, ShareProfileId } from "../types.ts";

export const SHARE_PROFILES: Record<ShareProfileId, ShareProfile> = {
    auto: {
        id: "auto",
        label: "Personalizados",
        subtitle: "1080p • 60fps • 12 Mbps",
        width: 1920,
        height: 1080,
        fps: 60,
        maxBitrateBps: 12_000_000,
        minBitrateBps: 4_000_000,
        opusBitrateBps: 192_000,
        contentHint: "motion",
        degradationPreference: "maintain-framerate"
    },
    game: {
        id: "game",
        label: "Juegos",
        subtitle: "1440p • 60fps • 18 Mbps",
        width: 2560,
        height: 1440,
        fps: 60,
        maxBitrateBps: 18_000_000,
        minBitrateBps: 6_000_000,
        opusBitrateBps: 192_000,
        contentHint: "motion",
        degradationPreference: "maintain-framerate"
    },
    text: {
        id: "text",
        label: "Compartir pantalla",
        subtitle: "Fuente • 15fps • Texto nítido",
        width: 2560,
        height: 1440,
        fps: 15,
        maxBitrateBps: 10_000_000,
        minBitrateBps: 2_500_000,
        opusBitrateBps: 128_000,
        contentHint: "detail",
        degradationPreference: "maintain-resolution"
    },
    cinema: {
        id: "cinema",
        label: "Cine / Vídeo",
        subtitle: "1080p60 • 14 Mbps • Audio 256 kbps",
        width: 1920,
        height: 1080,
        fps: 60,
        maxBitrateBps: 14_000_000,
        minBitrateBps: 2_000_000,
        opusBitrateBps: 256_000,
        contentHint: "motion",
        degradationPreference: "maintain-resolution"
    },
    saver: {
        id: "saver",
        label: "Ahorro / Móvil",
        subtitle: "720p30 • 3 Mbps • Bajo consumo",
        width: 1280,
        height: 720,
        fps: 30,
        maxBitrateBps: 3_000_000,
        minBitrateBps: 800_000,
        opusBitrateBps: 128_000,
        contentHint: "motion",
        degradationPreference: "balanced"
    }
};

export const PROFILE_LIST: ShareProfile[] = [
    SHARE_PROFILES.auto,
    SHARE_PROFILES.game,
    SHARE_PROFILES.text,
    SHARE_PROFILES.cinema,
    SHARE_PROFILES.saver
];

export function getProfile(id: string | undefined): ShareProfile {
    if (id && id in SHARE_PROFILES) return SHARE_PROFILES[id as ShareProfileId];
    return SHARE_PROFILES.auto;
}
