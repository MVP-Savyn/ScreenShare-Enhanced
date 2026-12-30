# ScreenShare Enhanced — Signaling Worker (Gratis / 0 config para usuarios)

Worker ligero de **Cloudflare Workers + Durable Objects** que transporta **únicamente** la señalización WebRTC (`< 5 KB` JSON por espectador), la tarjeta OpenGraph dorada (`/watch`) y la miniatura borrosa (`/preview.jpg`).
El vídeo y el audio siguen viajando **100% P2P directo** entre PCs.

## Despliegue único (2 minutos)

1. Crea una cuenta gratuita en https://dash.cloudflare.com (si no tienes una).
2. Abre PowerShell en esta carpeta y ejecuta:
   ```powershell
   cd "d:\PROJECTS\SavinCord\ScreenShare Enhanced\signaling-worker"
   npm install
   npx wrangler login
   npx wrangler deploy
   ```
3. Copia la URL que te devuelve Wrangler (ejemplo: `https://screenshare-signal.tu-usuario.workers.dev`).
4. Pruébala abriendo:
   `https://screenshare-signal.tu-usuario.workers.dev/health` → debe responder `{"ok":true,"service":"screenshare-signal-worker"}`.

## Siguiente paso en el plugin
Cuando tengas esa URL, pásamela y la conectamos en `daemon` y `plugin` como servidor de señalización por defecto (para que **ningún usuario** tenga que configurar nada ni sufrir límites 429 ni retrasos DNS de `trycloudflare.com`).
