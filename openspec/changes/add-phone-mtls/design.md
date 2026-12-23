# Design

## Context

Traefik stands in front. It can end TLS or pass it through; only passing it through lets the two ends check each other.

## Decisions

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
- [Flooding the handshake] → 64 at a time, 10 s each; paired phones may then have to retry.
