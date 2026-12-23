# Design

## Context

A reverse proxy with a public certificate stands in front. Neither it nor whitepaper may be trusted for the other: only the phone checks both.

## Decisions

### TLS inside TLS
The outer connection ends at the proxy (public certificate, checked against the phone's authorities), the inner one at whitepaper (pinned
key, phone's key). *Alternative:* passing the outer one through: the proxy's certificate is then never seen. *Alternative:* ending TLS at
the proxy only: it could read everything. The app's HTTP client makes the inner connection over a socket file in its private directory,
around which `gate.rs` puts the outer one. There is no way past the gate for that client.

### Post-quantum, category 5
Inner: SecP384r1MLKEM1024, AES-256-GCM, server signature ML-DSA-87. Outer: hybrid ML-KEM required, X25519MLKEM768 being what proxies offer;
certificates there are as public authorities issue them. The phone signs with P-256 because hardware-held keys matter more against today's
attackers than a post-quantum key in a file; the token inside the channel is a symmetric second factor.

### Pairing is confirmed on the console
The sign-in passes a proxy that could exchange both keys and stay in between for good. Phone and server therefore derive a 100-bit code from
both keys and the token. It is typed into the server's console, not into a web page, which the same proxy could change; the console answers with
a number that the app asks for, so neither step can be clicked away.

### Pinned raw public keys instead of a certificate authority
Each side compares the SHA-256 of the other's public key (RFC 7250). *Alternative:* an own CA signing phone certificates. Its key could
admit anyone if stolen, needs revocation lists, and strangers' certificates would have to be parsed. With a list of keys, removing a
phone is deleting a row. Both ends are ours, so no compatibility is lost.

### Pairing on the general port only
The app sends its public key with `/api/token/`; the answer has the public address and the server's fingerprint. The public port thus
has no exception for unknown phones. *Alternative:* a one-time code accepted on the public port, which would be the one door to attack.
The app refuses to pair over http, where the fingerprint could be exchanged on the way.

### Token and key together
A phone's token is stored with the phone's key and valid only on a connection made with it; every other token is refused on the phone
port. Every request looks the token up, so removal acts on open connections.

### Allow list of routes
The phone port answers 404 to everything the app does not use. A stolen phone cannot reach accounts, backups or keys.

### The phone never falls back
Once paired the app uses the phone port only; the internal address is kept just for signing in again.

### Server key outside of backups
A restored database could contain phones removed since. A server without a key makes a new one and forgets all phones.

## Risks / Trade-offs

- [The home router may not route its own public address back inside] → split DNS or hairpin NAT; the app says it has no connection.
- [Behind a TCP proxy the log shows the proxy's address] → accepted; nothing is decided by address.
- [Flooding the handshake] → 64 at a time, 10 s each; when full the oldest is dropped, so silent connections do not keep phones out.
