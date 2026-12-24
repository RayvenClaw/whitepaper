# Spec Delta

## ADDED Requirements

### Requirement: Signing in with keys
When signing in, the app SHALL ask the server for mutual TLS and, if it is offered, SHALL send the password only inside of it. Afterwards it SHALL
connect only that way and only to the holder of the same server key.

#### Scenario: Unencrypted address
- **WHEN** the address begins with `http://`
- **THEN** the app shows the server's key as a code and sends no password until the user confirmed it

#### Scenario: Server without it
- **WHEN** the server is paperless-ngx or an older whitepaper
- **THEN** signing in works as before, over `http://` after a warning

#### Scenario: Proxy in the way
- **WHEN** a reverse proxy leaves out the upgrade headers
- **THEN** signing in works as before, and the app's settings say what to change

#### Scenario: Someone else answers later
- **WHEN** another server, or a proxy without the server's key, answers at the address
- **THEN** neither token nor documents are sent and the app says so
