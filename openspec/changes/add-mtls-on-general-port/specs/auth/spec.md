# Spec Delta

## ADDED Requirements

### Requirement: Mutual TLS on the general port
The server SHALL offer mutual TLS on its general port at `/api/mtls/` through an HTTP upgrade to `whitepaper-mtls`, without any configuration, a
certificate or a reverse proxy. It SHALL use the server key and the algorithms of the phone port. A request without the upgrade headers
SHALL be answered with 426.

#### Scenario: No proxy, no certificate
- **WHEN** the app signs in at `http://192.168.1.5:8000`
- **THEN** the password, the token and all documents pass only inside a TLS 1.3 connection between app and server

#### Scenario: Behind an HTTP proxy
- **WHEN** a reverse proxy that passes on protocol upgrades is in front
- **THEN** the same works, and the proxy cannot read any of it

### Requirement: Tokens bound to phones on the general port
A token issued over such a connection SHALL be valid only on connections made with the same phone key. No other credential SHALL be valid there.
Without a phone port it SHALL be valid without an approval on the console and allow what an ordinary token of the user allows.

#### Scenario: Stolen token
- **WHEN** the token is used without the phone's key or with another one
- **THEN** the answer is 401

#### Scenario: Phone port opened later
- **WHEN** a phone port is configured after a phone signed in on the general port
- **THEN** that phone is refused on the phone port until it was approved on the console

### Requirement: Comparing the server's key
The web UI and `whitepaper phone list` SHALL show the server's key as the code the app shows.

#### Scenario: Asked by the app
- **WHEN** the app asks whether it found the right server
- **THEN** the user finds the same code under Settings → Security

### Requirement: Phone port without a reverse proxy
With `PAPERLESS_MTLS_ADDRESS=mtls://host[:port]` phones SHALL be told to connect to the phone port itself.

#### Scenario: Forwarded port
- **WHEN** a router forwards the port and no reverse proxy is there
- **THEN** approved phones connect, and everyone else is refused in the handshake
