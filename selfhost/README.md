# Servidor propio opcional (`selfhost/`)

ScreenShare Enhanced **funciona 100 % gratis y sin configurar nada** usando P2P directo (IPv4 + IPv6 + NAT-PMP/UPnP) + árbol Swarm + túnel rápido gratuito + Relay HTTPS de emergencia con audio Opus (128 kbps).

Esta carpeta es **totalmente opcional** para quien ya tenga un VPS o servidor propio y quiera:

1. **`coturn` (TURN propio):**
   - Atravesar NAT simétricos imposibles.
   - Ocultar la IP real del host activando **Solo TURN relay** (`forceTurnRelay`) en los ajustes del plugin.
   - Recomendado: usar **`turnRestSecret`** (`static-auth-secret` de `coturn.conf`) en lugar de usuario/contraseña estáticos. El plugin genera credenciales temporales HMAC-SHA1 para cada sesión, de modo que el secreto permanente nunca sale del PC del host.

2. **`LiveKit` (SFU opcional para audiencias grandes 10–200+):**
   - A diferencia de P2P/Swarm/TURN, un SFU permite que el host suba **una sola copia** al VPS y el servidor la reparta a decenas o cientos de espectadores sin saturar la red doméstica de nadie.
   - *Nota:* en `v1.3`, la integración nativa del cliente SFU (publicador/visor LiveKit automático dentro de `watch_html.rs`) queda preparada como campo de configuración (`customSfuUrl`) y Docker listo para desplegar, pendiente de cablear el cliente LiveKit JS/SDK en una iteración siguiente.

## Arranque rápido con Docker

### Solo `coturn` (TURN UDP + privacidad de IP)
1. Edita `coturn.conf`: cambia `CHANGE_ME_SECRET`, `stream.tudominio.com` y `TU_IP_PUBLICA`.
2. Abre puertos en el firewall del VPS (**solo UDP**): `3478/udp` y `49152-49252/udp` (sin TCP ni TLS para evitar latencia de retransmisión TCP).
3. Ejecuta:
   ```bash
   docker compose up -d
   ```
4. En Discord → Ajustes de **ScreenShare Enhanced**:
   - `customTurnUrl`: `turn:tu-vps.com:3478` (se fuerza `?transport=udp`)
   - `turnRestSecret`: el mismo valor de `static-auth-secret`
   - *(Opcional)* activa `forceTurnRelay` para ocultar tu IP real.

### `coturn` + `LiveKit SFU`
1. Edita `livekit.yaml` con tus claves (`keys:`).
2. Abre además `7880/tcp`, `7881/tcp` y `50000-50100/udp`.
3. Ejecuta:
   ```bash
   docker compose --profile sfu up -d
   ```
