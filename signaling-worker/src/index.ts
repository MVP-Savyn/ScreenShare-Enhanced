export interface Env {
    ROOMS: DurableObjectNamespace;
}

interface RoomMeta {
    hostName: string;
    sourceTitle: string;
    profile: string;
    joinToken: string;
    hostToken: string;
    previewToken: string;
    createdAtMs: number;
}

function escapeHtml(s: string): string {
    return s
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;");
}

function randomToken(bytes = 16): string {
    const arr = new Uint8Array(bytes);
    crypto.getRandomValues(arr);
    return Array.from(arr, b => b.toString(16).padStart(2, "0")).join("");
}

const CORS_HEADERS = {
    "Access-Control-Allow-Origin": "*",
    "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type"
};

export default {
    async fetch(req: Request, env: Env): Promise<Response> {
        const url = new URL(req.url);
        if (req.method === "OPTIONS") {
            return new Response(null, { status: 204, headers: CORS_HEADERS });
        }

        if (url.pathname === "/health") {
            return Response.json({ ok: true, service: "screenshare-signal-worker" }, { headers: CORS_HEADERS });
        }

        // Create a room with zero Cloudflare Quick Tunnel calls (<50ms globally!)
        if (url.pathname === "/api/room/create" && req.method === "POST") {
            const roomId = randomToken(5).toUpperCase();
            const doId = env.ROOMS.idFromName(roomId);
            const stub = env.ROOMS.get(doId);
            return stub.fetch(new Request(`${url.origin}/do/create?room=${roomId}`, req));
        }

        const roomId = (url.searchParams.get("room") || "").trim();
        if (!roomId || !/^[A-Za-z0-9_-]{4,32}$/.test(roomId)) {
            return new Response("Missing or invalid room", { status: 400, headers: CORS_HEADERS });
        }

        const stub = env.ROOMS.get(env.ROOMS.idFromName(roomId));
        return stub.fetch(req);
    }
};

export class SignalRoom implements DurableObject {
    private meta: RoomMeta | null = null;
    private previewBytes: ArrayBuffer | null = null;
    private sockets = new Map<WebSocket, { peerId: string; role: string; name: string }>();

    constructor(private state: DurableObjectState) {}

    private async loadMeta(): Promise<RoomMeta | null> {
        if (!this.meta) {
            this.meta = (await this.state.storage.get<RoomMeta>("meta")) || null;
        }
        return this.meta;
    }

    async fetch(req: Request): Promise<Response> {
        const url = new URL(req.url);

        if (url.pathname === "/do/create" && req.method === "POST") {
            const body: any = await req.json().catch(() => ({}));
            const roomId = url.searchParams.get("room") || "";
            const meta: RoomMeta = {
                hostName: String(body.hostName || "Host").slice(0, 64),
                sourceTitle: String(body.sourceTitle || "Pantalla").slice(0, 128),
                profile: String(body.profile || "Auto").slice(0, 48),
                joinToken: randomToken(16),
                hostToken: randomToken(16),
                previewToken: randomToken(12),
                createdAtMs: Date.now()
            };
            this.meta = meta;
            await this.state.storage.put("meta", meta);
            const wsProto = url.protocol === "https:" ? "wss:" : "ws:";
            return Response.json(
                {
                    roomId,
                    joinToken: meta.joinToken,
                    hostToken: meta.hostToken,
                    previewToken: meta.previewToken,
                    watchUrl: `${url.origin}/watch?room=${roomId}&token=${meta.joinToken}`,
                    publicWsUrl: `${wsProto}//${url.host}/ws?room=${roomId}&token=${meta.hostToken}&role=host`,
                    previewUploadUrl: `${url.origin}/api/room/preview?room=${roomId}&token=${meta.hostToken}`
                },
                { headers: CORS_HEADERS }
            );
        }

        const meta = await this.loadMeta();
        if (!meta) {
            return Response.json({ alive: false, error: "room_not_found" }, { status: 404, headers: CORS_HEADERS });
        }

        const token = url.searchParams.get("token") || "";

        if (url.pathname === "/api/room-alive") {
            const alive = token === meta.joinToken || token === meta.hostToken;
            return Response.json({ alive }, { status: alive ? 200 : 404, headers: CORS_HEADERS });
        }

        if (url.pathname === "/api/room/preview" && req.method === "POST") {
            if (token !== meta.hostToken) return new Response("forbidden", { status: 403 });
            const buf = await req.arrayBuffer();
            if (buf.byteLength === 0 || buf.byteLength > 512 * 1024) {
                return new Response("invalid preview size", { status: 400 });
            }
            this.previewBytes = buf;
            return Response.json({ ok: true, bytes: buf.byteLength }, { headers: CORS_HEADERS });
        }

        if (url.pathname === "/preview.jpg") {
            if (token !== meta.previewToken && token !== meta.joinToken) {
                return new Response("forbidden", { status: 403 });
            }
            if (!this.previewBytes) return new Response("not found", { status: 404 });
            return new Response(this.previewBytes, {
                headers: {
                    "Content-Type": "image/jpeg",
                    "Cache-Control": "no-store, private",
                    ...CORS_HEADERS
                }
            });
        }

        if (url.pathname === "/watch" || url.pathname === "/watch/") {
            if (token !== meta.joinToken) return new Response("Sala no encontrada o enlace caducado", { status: 403 });
            const roomId = url.searchParams.get("room") || "";
            const title = `Ver ${meta.sourceTitle} — ${meta.hostName}`;
            const desc = `En directo por ${meta.hostName} • Perfil ${meta.profile} • P2P Directo`;
            const ogImg = `${url.origin}/preview.jpg?room=${roomId}&token=${meta.previewToken}`;
            const html = `<!doctype html><html lang="es"><head><meta charset="utf-8"/>
<title>${escapeHtml(title)}</title>
<meta property="og:type" content="website"/>
<meta property="og:site_name" content="ScreenShare Enhanced"/>
<meta property="og:title" content="${escapeHtml(title)}"/>
<meta property="og:description" content="${escapeHtml(desc)}"/>
<meta property="og:image" content="${escapeHtml(ogImg)}"/>
<meta name="twitter:card" content="summary_large_image"/>
<meta name="theme-color" content="#f5c542"/>
<style>body{margin:0;background:#000;color:#fff;font-family:system-ui,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh}p{opacity:.85}</style>
</head><body><p>Conectando señalización P2P para <b>${escapeHtml(meta.hostName)}</b>…</p></body></html>`;
            return new Response(html, { headers: { "Content-Type": "text/html; charset=utf-8" } });
        }

        if (url.pathname === "/ws") {
            const role = url.searchParams.get("role") === "host" ? "host" : "viewer";
            const expected = role === "host" ? meta.hostToken : meta.joinToken;
            if (token !== expected) return new Response("forbidden", { status: 403 });

            const pair = new WebSocketPair();
            const [client, server] = Object.values(pair);
            server.accept();

            const peerId = randomToken(4);
            const name = (url.searchParams.get("name") || (role === "host" ? meta.hostName : "Espectador")).slice(0, 48);
            this.sockets.set(server, { peerId, role, name });

            const peers = Array.from(this.sockets.values()).map(p => ({ peerId: p.peerId, role: p.role, name: p.name }));
            server.send(JSON.stringify({
                type: "welcome",
                peerId,
                role,
                hostName: meta.hostName,
                sourceTitle: meta.sourceTitle,
                profile: meta.profile,
                peers
            }));

            this.broadcast(JSON.stringify({ type: "peer-joined", peer: { peerId, role, name } }), server);

            server.addEventListener("message", ev => {
                if (typeof ev.data !== "string") return;
                try {
                    const msg = JSON.parse(ev.data);
                    const to = typeof msg.to === "string" ? msg.to : null;
                    msg.from = peerId;
                    const out = JSON.stringify(msg);
                    if (to) {
                        for (const [ws, info] of this.sockets) {
                            if (info.peerId === to) {
                                ws.send(out);
                                break;
                            }
                        }
                    } else {
                        this.broadcast(out, server);
                    }
                } catch {}
            });

            const onClose = () => {
                this.sockets.delete(server);
                this.broadcast(JSON.stringify({ type: "peer-left", peerId }));
                if (role === "host") {
                    this.broadcast(JSON.stringify({ type: "room-closed", reason: "El host cerró la transmisión." }));
                    this.meta = null;
                    this.previewBytes = null;
                    void this.state.storage.deleteAll();
                }
            };
            server.addEventListener("close", onClose);
            server.addEventListener("error", onClose);

            return new Response(null, { status: 101, webSocket: client });
        }

        return new Response("not found", { status: 404 });
    }

    private broadcast(msg: string, exclude?: WebSocket) {
        for (const ws of this.sockets.keys()) {
            if (ws === exclude) continue;
            try { ws.send(msg); } catch {}
        }
    }
}
