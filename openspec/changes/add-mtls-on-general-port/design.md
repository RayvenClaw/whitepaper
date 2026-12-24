# Design

## Decisions

### HTTP Upgrade
The app asks `GET /api/mtls/` with `Connection: Upgrade` and `Upgrade: whitepaper-mtls`; after `101` both speak TLS on that connection, and HTTP
inside of it. HTTP proxies are meant to pass this on as they do for WebSockets, and without a proxy it works on any port.
*Alternative:* telling TLS from HTTP by the first byte on the port: works only without a proxy. *Alternative:* client certificates in the outer
TLS connection: the proxy would have to check them and could still read everything. *Alternative:* real WebSocket frames: a second layer of
framing on both sides, for proxies that inspect them.

### The same keys, algorithms and connections as on the phone port
Raw public keys, ML-KEM-1024 with P-384, AES-256-GCM, ML-DSA-87. One implementation for both ways in.

### Any phone key is accepted in the handshake
On the general port anyone may knock anyway. Who a key belongs to shows with the token, looked up for every request, so removal acts at once. The
first request is the sign-in, whose token is bound to the key that made the connection.

### No approval on the console, no list of allowed routes
Both guard the phone port because it faces the internet. On the general port the password alone opens everything, so they would only be in the
way. A phone that signed in there is not let in by a phone port opened later; it has to be approved for that.

### Trust in the server's key
With `https://` the certificate vouches for whoever shows the key while signing in. With `http://` nothing does: the app shows the key as a code of
100 bits, which the web page and `whitepaper phone list` show too, and sends nothing before the user confirmed it. After that only
this key is accepted. Without `https://` and without mutual TLS the app asks as before whether to go on unencrypted.

### Falling back only while signing in
If the server does not know `/api/mtls/`, or a proxy leaves out the headers, the app signs in as before; in the second case its settings say why.
Who could cause that on purpose sits where the password passes anyway. Once signed in with keys, the app never goes back.

### A phone port without a proxy
`PAPERLESS_MTLS_ADDRESS=mtls://host:port` tells phones that no TLS of a proxy is around the port. It is said by the server and not tried out by
the app, so nobody on the way can take the outer layer off unnoticed.

## Risks / Trade-offs

- [A proxy ends long idle connections] → the app makes a new one, as with any connection.
- [Strangers can start handshakes on the general port] → 64 at a time, 10 s each, as on the phone port.
- [After a restore the server has a new key] → the app says so, and signing in again confirms the new one.
