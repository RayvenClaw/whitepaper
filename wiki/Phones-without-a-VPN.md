This is optional. You keep whitepaper itself (web UI, API, share links) inside your home or VPN, and make only a second port public. It lets in phones you paired and
refuses everyone else before a single request is read.

| | general port, 8000 | phone port, off by default |
|---|---|---|
| reachable from | home network or VPN | the internet |
| lets in | browsers, tokens, passwords | paired phones only |
| serves | everything | what the app needs every day; no sign-in, accounts, settings, backups, share links or web pages |

## Without a reverse proxy

1. In `.env`:

   ```sh
   PAPERLESS_MTLS_PORT=8443
   PAPERLESS_MTLS_ADDRESS=mtls://phone.example.org:8443
   ```

   The address is the name (or IP address) and port under which your router can be reached from outside.
2. In `compose.yaml`, publish the port as well:

   ```yaml
       ports:
         - "${WHITEPAPER_HTTP_PORT:-8000}:8000"
         - "8443:8443"
   ```
3. Run `docker compose up -d`, and forward port 8443 in your router to this computer. **Do not forward port 8000.**
4. [Pair the phone](#pair-a-phone).

## Behind a reverse proxy

The proxy ends TLS for a public name with an ordinary certificate and passes on **the plain TCP stream**. An HTTP router, or Cloudflare's proxy, cannot do that. It has to offer
TLS 1.3 with X25519MLKEM768: Traefik 3.4 or newer, or anything with OpenSSL 3.5 or newer.

Set `PAPERLESS_MTLS_ADDRESS` to the bare name, e.g. `phone.example.org` (with `:port` if it is not 443).

* **Traefik**: [`compose.traefik.yaml`](https://github.com/RayvenClaw/whitepaper/blob/main/compose.traefik.yaml) has it ready, with a router for the web UI that only the VPN reaches. Its first lines say what Traefik needs.
* **nginx**: a `stream` block with `listen 443 ssl; ssl_protocols TLSv1.3; ssl_certificate …; proxy_pass whitepaper:8443;`
* **HAProxy**: `mode tcp` with `bind … ssl crt …`

## Pair a phone

1. At home or over the VPN, sign in with the app at the *internal* `https://` address. The app shows a code.
2. In a terminal on the server: `docker compose exec whitepaper whitepaper phone approve <code>`
3. Type the number it answers into the app.

> [!CAUTION]
> If the server does not accept the code, do not go on: something between phone and server exchanged the keys.

From then on the app uses the public name for everyday things. Administration, sharing and changing files still need the internal address.

## Lose a phone

Remove it under *Settings → Security → Phones*, or with `whitepaper phone remove <id>`. It is shut out at once. Phones not used for 90 days are forgotten.

How this is protected, step by step: [docs/phones.md](https://github.com/RayvenClaw/whitepaper/blob/main/docs/phones.md).
