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
