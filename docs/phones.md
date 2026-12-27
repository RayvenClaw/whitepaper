# Phones and mutual TLS

How the [Android app](android.md) and the server talk to each other. The first part needs no setting up. The second is for phones that shall reach
the server from the internet without a VPN.

## Mutual TLS between app and server

When you sign in with the app at the server's ordinary address, both make a connection of their own inside of it, with keys on both sides.
No second port, no certificate, no reverse proxy and no setting is needed, and it works with any of them in place:

```
 phone ══ http:// or https://, a reverse proxy or none ══ whitepaper, port 8000
   └───── TLS 1.3 inside: this phone's key ◄──► this server's key ─────┘
```

* **Nobody in between can read or change anything**: not on the same Wi-Fi with a plain `http://192.168.…` address, and not a reverse proxy or
  whoever took it over. That goes for the password, too: it is sent only inside.
* **A stolen token is worth nothing.** It works only together with the phone's key, which is made inside Android's key store and cannot leave it.
* **The phone never falls back** to an unprotected connection once it signed in this way, and talks to no server with another key.
* With an `https://` address the certificate tells that it is your server. With `http://` nothing does, so the app shows the server's key as a
  code before it sends the password: compare it with *Settings → Security → Phones* on the web page, or with `whitepaper phone list`.

It protects the connection and is no wall around the server: the phone may do what its user may do, and the port still answers browsers. To let phones in
from the internet but nobody else, see the [next section](#phones-without-a-vpn).

A reverse proxy has to pass on the headers for changing the protocol, as for WebSockets. Traefik and Caddy do so by themselves; nginx needs
`proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade";`. If it does not, the app signs in as
before, protected by the proxy's certificate alone, and says so in its settings. Phones that signed in with an older version keep working; sign in
again to protect them. The algorithms are the same as [below](#phones-without-a-vpn).

## Phones without a VPN

This is optional and adds a wall: keep whitepaper itself (web UI, API, share links) inside your VPN and make only a second port public. It
speaks mutual TLS with phones you paired and refuses everyone else before a single byte of HTTP is read. A reverse proxy in front of it is
optional.

| | general port (`PAPERLESS_PORT`, 8000) | phone port (`PAPERLESS_MTLS_PORT`, off by default) |
|---|---|---|
| reachable from | VPN / home network only | the internet, straight or through a reverse proxy |
| lets in | browser sessions, tokens, passwords | paired phones: their key **and** that phone's own token |
| serves | everything | what the app needs; no sign-in, accounts, settings, backups, share links or web pages |

With a reverse proxy, the phone puts one TLS connection inside another and checks them in this order. If one is not right it stops there. Without
one, the first step falls away:

```
 phone ══ 1. TLS: is this the proxy's public certificate, for its name? ══ reverse proxy
   └───── 2. TLS inside it: does the server hold the key I was paired with? ─────────────── whitepaper
          3. only now the phone shows its own key; is it one that was approved? ◄────────── whitepaper
          4. only now the phone sends its token and asks for documents ───────────────────►
```

Only the phone sees the whole chain. The reverse proxy passes on bytes it cannot read, and learns neither the token nor which phone it
is. whitepaper knows nothing of the proxy's certificate. Taking over one of the two is not enough to pass for the other.

**Set up**

1. Set `PAPERLESS_MTLS_PORT=8443` and `PAPERLESS_MTLS_ADDRESS`:
   * without a reverse proxy to `mtls://phone.example.org:8443`, the name (or IP address) and port that lead to this port from outside, for example by
     port forwarding in your router. That is all; go on with step 3.
   * with one to `phone.example.org` (the public name, with `:port` if it is not 443).
2. Let the reverse proxy end TLS for that name with a public certificate and pass on **the plain TCP stream** to the port:
   * Traefik: a *TCP* router with `tls=true`; [`compose.traefik.yaml`](../compose.traefik.yaml) has it, with the VPN-only router for the web UI.
   * nginx: `stream { server { listen 443 ssl; ssl_protocols TLSv1.3; ssl_certificate …; proxy_pass whitepaper:8443; } }`; HAProxy: `mode tcp` with `bind … ssl crt …`.

   The proxy must offer TLS 1.3 with X25519MLKEM768 (Traefik 3.4+, or anything with OpenSSL 3.5+). An HTTP proxy (an HTTP router, Cloudflare's
   proxy) cannot pass it on.
3. At home or over the VPN, sign in with the app at the *internal* `https://` address, with password and second factor. The app shows a code.
4. In a terminal on the server: `docker compose exec whitepaper whitepaper phone approve <code>`. Type the number it answers into the app.
   **If the server does not accept the code, do not go on**: something between phone and server exchanged the keys.

From then on the app uses the public name for everything you do every day, and the VPN is no longer needed for that. What the phone port does not
serve (administration, sharing, changing files, your account) works from the phone, too, but only where it reaches the *internal* address: at home or over the VPN.

**How it is protected**

* Inside connection: TLS 1.3 and nothing to negotiate. Key exchange with ML-KEM-1024 *and* P-384 (both would have to be broken), AES-256-GCM,
  and a server key of ML-DSA-87: post-quantum algorithms at the highest security level. What is recorded today cannot be read with a quantum computer later.
* The phone's key is made inside Android's key store (in a separate security chip where there is one) and cannot be exported. Such chips
  only do P-256, which is not post-quantum; the token, more than 150 random bits sent inside, covers for that.
* Each side accepts exactly the other's key. There is no certificate authority for the inner connection that could be stolen or tricked.
* The code compares both keys and the token over a way no proxy can touch, your terminal. Someone who knows the password still cannot pair a phone.
* A stolen token is useless without the phone, on both ports. A phone cannot get a token, change a password or reach administration,
  delete documents for good (only move them to the trash) or give them to someone else.
* Without the right name (SNI) the server does not even show its key. Connections that say nothing do not keep phones out.
* **Settings → Security → Phones** or `whitepaper phone remove <id>` shuts a phone out at once, open connections included. Phones
  not used for 90 days are forgotten.
* The server's key is `phone-port.mldsa87.key` in the data directory, the same one for both ports. It is not in backups: after a restore, sign in
  again with the phones.

What remains: whoever holds an unlocked phone sees what is on it, so use a screen lock and remove lost phones. Whoever takes over the server
itself has the documents. The proxy in front of the *web UI* does see passwords typed there, and yours while pairing. The public port can be flooded like any other.
