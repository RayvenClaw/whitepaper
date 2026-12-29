# Spec Delta

## ADDED Requirements

### Requirement: One superuser stays
The only active superuser SHALL NOT be deleted, deactivated or made an ordinary user.

#### Scenario: Last one
- **WHEN** the only superuser switches their own account off
- **THEN** the answer is 400 and says to make another account superuser first

### Requirement: Usernames
New and changed usernames SHALL have 1 to 150 letters, digits and `@.+-_`, as in paperless-ngx. Names that are there already SHALL go on working.

#### Scenario: Blank
- **WHEN** a username is changed to a space
- **THEN** the answer is 400 and nothing else in that request takes effect

### Requirement: The state of the server is for staff
`GET /api/status/` SHALL be answered to staff and superusers only.

#### Scenario: Ordinary user
- **WHEN** an account that is neither asks for it
- **THEN** the answer is 403

### Requirement: Failed sign-ins in the log
Every failed sign-in, with a password or Basic authentication, SHALL be logged in one line with the username and the address of the client, without colour codes when the log is no terminal.
`X-Forwarded-For` SHALL count only from a private address, and of it only the last address that is not private.

#### Scenario: Made-up address
- **WHEN** a client sends `X-Forwarded-For: 1.2.3.4` through a reverse proxy, which adds the address it sees
- **THEN** the log has the address the proxy saw

### Requirement: Owners and permissions that exist
An `owner` that is neither `null` nor an existing user, and a `set_permissions` with anything but existing users and groups, SHALL be refused with 400 before anything of the request takes effect.

#### Scenario: Not a number
- **WHEN** a client sends `{"owner": [3]}` for a document of the user 1
- **THEN** the answer is 400 and the document still belongs to user 1, instead of to nobody, which everybody can see

#### Scenario: Unknown user
- **WHEN** a document is shared with the user 999, who does not exist
- **THEN** the answer is 400, instead of a success that shared it with nobody

### Requirement: Whoever comes back stays signed in
The cookie of a session SHALL be prolonged along with the session: opening the web UI SHALL set it anew for 14 days.

#### Scenario: Every day for a month
- **WHEN** somebody signs in and opens the web UI every day
- **THEN** they are still signed in after a month

### Requirement: Accounts as wanted
An account SHALL be made as wanted or not at all. The web UI and the app SHALL send only what was changed about an account.

#### Scenario: Group that is gone
- **WHEN** a new account is to be in a group that was deleted meanwhile
- **THEN** the answer is 400, and the username is still free
