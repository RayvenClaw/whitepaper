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
