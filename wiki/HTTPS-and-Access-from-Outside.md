whitepaper itself speaks plain HTTP. In your own network that may do; the [Android app](Android-App) protects its connection by itself even then. For anything else:

| You want | Use |
|---|---|
| browser and phones, from everywhere, only for you | **a VPN**, such as WireGuard. The simplest safe way. |
| only phones from outside, without a VPN | [the phone port](Phones-without-a-VPN) |
| the web UI on the internet, e.g. for share links | a reverse proxy with HTTPS, and [two-factor sign-in](Security#your-account) for every account |

Never make port 8000 public without HTTPS in front of it.

## What a reverse proxy has to do

* Pass on `Host`, and set `X-Forwarded-Proto` to `https`. The session cookie is then marked as secure.
* Set `X-Forwarded-For`, so that the log has the real address of failed sign-ins. It counts only if the proxy connects from a private address.
* Pass on the headers for changing the protocol, as for WebSockets. The app needs this for its own protected connection.
* Allow large uploads.

**Caddy** does all of it by itself:

```
paper.example.org {
    reverse_proxy whitepaper:8000
}
```

**Traefik** needs no special settings either. [`compose.traefik.yaml`](https://github.com/RayvenClaw/whitepaper/blob/main/compose.traefik.yaml) is an example where only the VPN reaches the web UI.

**nginx**:

```nginx
server {
    listen 443 ssl;
    server_name paper.example.org;
    ssl_certificate     /path/to/fullchain.pem;
    ssl_certificate_key /path/to/privkey.pem;

    client_max_body_size 0;

    location / {
        proxy_pass http://127.0.0.1:8000;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
    }
}
```

If the proxy runs on the same computer, publish the port only there, so that nobody gets past it. In `compose.yaml`:

```yaml
    ports:
      - "127.0.0.1:8000:8000"
```

## fail2ban

Failed sign-ins are logged one per line: `failed login for user "…" from <address>`. whitepaper throttles by itself, too: after 8 failed attempts for a name it refuses more for a minute.
