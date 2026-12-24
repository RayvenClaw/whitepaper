# Spec Delta

## Purpose
What is managed on the server from the app, and that the app can do what the web UI can.

## ADDED Requirements

### Requirement: Keeping up with the web UI
Everything that works in the web UI SHALL work in the app and be possible to do from there. The only exceptions SHALL be what is about the browser's window itself, each with its reason in `mobile/parity.json`. The web UI's tests SHALL fail while the app lacks a request, page, setting, column, filter or bulk action that the web UI has.

#### Scenario: A feature for the web UI only
- **WHEN** the web UI gains a button that sends a new request, and the app does not
- **THEN** `npm test` fails and names the request

#### Scenario: A feature leaves the app
- **WHEN** something is removed from the app that the web UI still has
- **THEN** `npm test` fails and names it

### Requirement: Changing documents
The app SHALL change every field of a document that the web UI can, and SHALL offer its page tools, share links, permissions and suggestions. Labels and fields SHALL be changeable without a connection, for one document or several.

#### Scenario: Several documents without a connection
- **WHEN** the user ticks three documents on a train and sets a custom field
- **THEN** all three show it at once and the server has it after the next sync

#### Scenario: A page is deleted
- **WHEN** the user deletes a page
- **THEN** the app asks first, shows that the server is working, and then shows the document without that page

### Requirement: Finding documents
The app SHALL offer the filters, orders and searches of the web UI, SHALL show every saved view, and SHALL save the present conditions as one.

#### Scenario: View with a condition only the server knows
- **WHEN** a saved view has a condition the phone cannot apply itself
- **THEN** the app shows the documents the server found at the last sync, also without a connection

### Requirement: Administration and account
The app SHALL offer users and groups, the server's backup, settings, state, tasks and the import from paperless-ngx to those who may use them, and to everybody their profile, password, second factor, sessions, phones and API token. What the account may not do SHALL NOT be offered as far as the app knows, and the server SHALL decide in any case.

#### Scenario: Wrong password
- **WHEN** the user changes the password and the current one is wrong
- **THEN** nothing is changed and the app says why

### Requirement: Paired phones
What the port for paired phones does not serve the app SHALL ask for at the server's ordinary address only, with the phone's key, and SHALL say where it is possible if that address does not answer. The port SHALL NOT serve more because of this.

#### Scenario: Away from home
- **WHEN** a paired phone without the VPN opens the users
- **THEN** the app says that this works at home or over the VPN, and nothing was asked through the public port

#### Scenario: At home
- **WHEN** the same phone reaches the server's ordinary address
- **THEN** the page works without signing in again
