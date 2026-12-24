# Proposal

## Why

Mutual TLS between app and server needed a second port, a public name and a reverse proxy that passes on a plain TCP stream. Whoever
runs whitepaper at home, straight on `http://192.168.…:8000`, or behind an ordinary HTTP proxy had none of it. It should be what it is
in the first place: a protection of what app and server say to each other, wherever they meet.

## What Changes

- The app speaks mutual TLS with the server's ordinary port, inside of whatever leads there: plain HTTP, HTTPS, an HTTP reverse proxy.
  It is always on and there is nothing to configure.
- The password is sent only inside of it. On an unencrypted address the user compares the server's key first.
- What a phone may do there does not change: it is the same as before with an ordinary token.
- The port for paired phones stays as an option for those who make nothing else public. It works without a reverse proxy now, too.

## Capabilities

### New Capabilities
None.

### Modified Capabilities
- `auth`: mutual TLS on the general port, tokens bound to phones there.
- `mobile/app-shell`: signing in.

## Impact

`src/phone.rs`, token lookup, `/api/mtls/`; the app's `gate.rs`, `door.rs` and sign-in. `hyper` and `hyper-util`, which axum uses already, become
direct dependencies. Phones that signed in before keep their ordinary token until they sign in again. Older apps work as before.
