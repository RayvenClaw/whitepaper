# Spec Delta

## ADDED Requirements

### Requirement: Phone port
With `PAPERLESS_MTLS_PORT` and `PAPERLESS_MTLS_ADDRESS` set, the server SHALL listen on a second port that completes a TLS 1.3 handshake only with phones whose public key is registered, and SHALL NOT process any request of others. An incomplete configuration SHALL fail startup.

#### Scenario: Unknown key
- **WHEN** a client connects without a key, with an unregistered key, or with a registered public key it cannot sign for
- **THEN** the connection ends in the handshake

#### Scenario: Scanner
- **WHEN** a client does not ask for the configured name
- **THEN** the server's key is not shown

### Requirement: Limited surface
The phone port SHALL serve only the routes the app uses, and SHALL NOT serve sign-in, accounts, settings, backups, share links or the web UI.

#### Scenario: Administrator's phone
- **WHEN** a paired phone of an administrator asks for `/api/users/`
- **THEN** the answer is 404

### Requirement: Tokens bound to phones
A token issued while pairing SHALL be valid only on the phone port over a connection made with that phone's key. No other credential SHALL be valid there.

#### Scenario: Stolen token
- **WHEN** a phone's token is used on the general port or with another phone's key
- **THEN** the answer is 401

### Requirement: Removing phones
Users SHALL be able to list and remove their phones; removal SHALL take effect at once, also on open connections. Phones not used for 90 days SHALL be refused.

#### Scenario: Lost phone
- **WHEN** a phone is removed while it is connected
- **THEN** its next request is refused and it cannot connect again
