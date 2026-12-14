## ADDED Requirements

### Requirement: Token authentication
`POST /api/token/` with `username` and `password` SHALL return `{"token": "<key>"}`; subsequent requests with `Authorization: Token <key>` SHALL authenticate.

#### Scenario: Obtain and use token
- **WHEN** valid credentials are posted to `/api/token/`
- **THEN** the returned token authenticates `GET /api/documents/`

#### Scenario: Bad credentials
- **WHEN** invalid credentials are posted
- **THEN** the server returns 400 with `{"non_field_errors": [...]}`

### Requirement: Browser sessions
`POST /api/auth/login/` SHALL create a server-side session delivered as an `HttpOnly; SameSite=Lax` cookie (`Secure` behind HTTPS), expiring after 14 days of inactivity; `POST /api/auth/logout/` SHALL destroy it. State-changing requests authenticated by cookie SHALL be refused unless they carry the same-origin marker header (`X-Requested-With`) and, when an `Origin` is sent, it matches the host. Sessions SHALL be listable and revocable via `/api/profile/sessions/`.

#### Scenario: Cookie is not script-readable
- **WHEN** a user signs in through the web UI
- **THEN** the session cookie is `HttpOnly` and no credential is stored in `localStorage`

#### Scenario: Cross-site write
- **WHEN** a page on another origin submits a write using the victim's cookie
- **THEN** the request is refused with 403

#### Scenario: Logout
- **WHEN** the user signs out
- **THEN** the session is deleted server-side and the old cookie no longer authenticates

### Requirement: Alternate schemes
The server SHALL also accept HTTP Basic auth for accounts without two-factor authentication; accounts with two-factor authentication SHALL be refused on Basic auth and use API tokens.

#### Scenario: Basic auth
- **WHEN** a script sends `Authorization: Basic …` for a user without 2FA
- **THEN** the request is authenticated as that user

### Requirement: Two-factor authentication
Users SHALL be able to enable TOTP (RFC 6238, SHA-1, 6 digits, 30 s) through `GET/POST/DELETE /api/profile/totp/` (same shapes as paperless-ngx: secret, `otpauth` URL and QR SVG; activation returns 10 single-use recovery codes). With 2FA on, `/api/token/` and `/api/auth/login/` SHALL require a valid `code` (TOTP or recovery code); a TOTP time step SHALL be accepted only once; administrators SHALL be able to reset a user's 2FA.

#### Scenario: Enrolment
- **WHEN** a user scans the QR code and submits a valid code
- **THEN** 2FA is enabled and ten recovery codes are returned once

#### Scenario: Missing or replayed code
- **WHEN** a user with 2FA signs in without a code, or reuses a code from the same time step
- **THEN** the server answers 400 ("MFA code is required" / "Invalid MFA code")

#### Scenario: Recovery code
- **WHEN** a user signs in with an unused recovery code
- **THEN** it is accepted once and then invalid

### Requirement: Password rules
New passwords (user creation, profile change, administrator reset) SHALL be at least 8 characters, not entirely numeric and not equal to the username. From a browser session, changing the password SHALL require the current password and SHALL sign out the user's other sessions; an administrator reset SHALL sign the user out everywhere. Repeated failed sign-ins SHALL be throttled.

#### Scenario: Weak password
- **WHEN** a password shorter than 8 characters is submitted
- **THEN** the server answers 400 with a validation message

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
