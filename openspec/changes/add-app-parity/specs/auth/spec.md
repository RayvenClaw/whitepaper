# Spec Delta

## ADDED Requirements

### Requirement: Confirming the password from the app
A current password that a client sends when it changes the password or switches off the second factor SHALL be right, whatever the client signed in with. The app SHALL always ask for it.

#### Scenario: Unlocked phone in other hands
- **WHEN** somebody tries to change the password in the app without knowing the present one
- **THEN** the server refuses

### Requirement: New API token from a phone
Generating an API token SHALL end all others of the account except that of the phone it was asked for from.

#### Scenario: Token for a script
- **WHEN** the user generates a token in the app
- **THEN** that phone stays signed in, and other phones and scripts have to sign in again
