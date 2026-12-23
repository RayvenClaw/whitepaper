# Spec Delta

## ADDED Requirements

### Requirement: Pairing
When signing in at a server with a phone port the app SHALL register a key that cannot be exported from Android's key store, and SHALL afterwards connect only through that port and only to the holder of the server's key it received. It SHALL NOT pair over an unencrypted connection.

#### Scenario: Someone else answers
- **WHEN** another server answers at the paired address
- **THEN** nothing is sent to it and the app says so, without an offer to trust it

#### Scenario: Removed on the server
- **WHEN** the server no longer knows the phone
- **THEN** documents and queue stay on the phone and the app asks to sign in again

### Requirement: Order of trust
Before anything of the inner connection leaves the phone, the app SHALL have checked the reverse proxy's certificate (name, validity, authority) over TLS 1.3 with a post-quantum key exchange. It SHALL show its own key only after the server proved to hold the paired key, and SHALL send its token only after that. It SHALL send nothing before the pairing was confirmed on both sides.

#### Scenario: Wrong proxy, right server
- **WHEN** the proxy's certificate is for another name or from an unknown authority, and the right server is behind it
- **THEN** the app sends nothing through it and says why

#### Scenario: Right proxy, wrong server
- **WHEN** the proxy leads to a server with another key
- **THEN** neither the phone's key nor its token is sent
