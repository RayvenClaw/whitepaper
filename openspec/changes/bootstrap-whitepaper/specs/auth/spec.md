## ADDED Requirements

### Requirement: Token authentication
`POST /api/token/` with `username` and `password` SHALL return `{"token": "<key>"}`; subsequent requests with `Authorization: Token <key>` SHALL authenticate.

#### Scenario: Obtain and use token
- **WHEN** valid credentials are posted to `/api/token/`
- **THEN** the returned token authenticates `GET /api/documents/`

#### Scenario: Bad credentials
- **WHEN** invalid credentials are posted
- **THEN** the server returns 400 with `{"non_field_errors": [...]}`

### Requirement: Alternate schemes
The server SHALL also accept HTTP Basic auth, cookie sessions (with CSRF for unsafe methods from the SPA), and `PAPERLESS_AUTO_LOGIN_USERNAME` / remote-user header auth when configured.

#### Scenario: Basic auth
- **WHEN** a script sends `Authorization: Basic …`
- **THEN** the request is authenticated as that user

### Requirement: Users, groups, permissions
The server SHALL implement users, groups, global permissions (`add_document`, …), and per-object `owner` plus `set_permissions` (`view`/`change` for users and groups), and SHALL filter all queries by what the caller may view.

#### Scenario: Private document
- **WHEN** user A owns a document with no view grants and user B lists documents
- **THEN** the document is absent for B and `GET` returns 404

#### Scenario: Shared view
- **WHEN** A grants B `view`
- **THEN** B can read but not modify it

### Requirement: Secure credential storage
Passwords SHALL be hashed with argon2id; tokens SHALL be stored hashed; the first-run admin SHALL come from `PAPERLESS_ADMIN_USER`/`PAPERLESS_ADMIN_PASSWORD` or a one-time generated password logged at startup.

#### Scenario: First start
- **WHEN** the database is empty and no admin vars are set
- **THEN** an admin is created with a random password printed once to the log
