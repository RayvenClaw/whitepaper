# Proposal

## Why

The archive should be reachable only inside the owner's VPN, yet the phone should sync everywhere without one. That needs a public
port on which nobody but the owner's phones gets anywhere.

## What Changes

- An optional second port speaks mutual TLS with paired phones only and serves only what the app needs.
- Phones pair during an ordinary sign-in on the general, internal port.
- Paired phones can be listed and removed in the web UI and on the command line.

## Capabilities

### New Capabilities
None.

### Modified Capabilities
- `auth`: tokens bound to a phone's key; the phone port.
- `mobile/app-shell`: pairing and connecting through the phone port.

## Impact

`src/phone.rs`, token lookup, one migration, new server dependencies (rustls, tokio-rustls, aws-lc-rs, socket2), the app's connection
code and Android's key store. Without `PAPERLESS_MTLS_PORT` nothing changes.
