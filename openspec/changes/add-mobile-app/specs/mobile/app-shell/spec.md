# Spec Delta

## Purpose
How the Android app connects to a server, keeps the account, and behaves as an ordinary Android app.

## ADDED Requirements

### Requirement: Connecting
The app SHALL sign in with server address, user name, password and, where the account needs it, a second-factor code, and SHALL keep only the resulting API token, never the password. An address without a scheme SHALL be tried as https. An unencrypted (http) address SHALL be used only after the user confirms it.

#### Scenario: Account with two-factor authentication
- **WHEN** the server answers that a code is required
- **THEN** the app asks for the code and signs in with it

#### Scenario: Unencrypted address
- **WHEN** the user enters an `http://` address
- **THEN** the app says that password and documents would be readable on the network and continues only after confirmation

### Requirement: Certificate trust
The app SHALL accept certificates trusted by the phone, including certificate authorities the user installed. For any other certificate it SHALL show the SHA-256 fingerprint and connect only after the user trusts exactly that certificate. It SHALL refuse a certificate that changed afterwards unless it is trusted by the phone.

#### Scenario: Self-signed server
- **WHEN** the server uses a self-signed certificate
- **THEN** the fingerprint is shown, and after the user trusts it the connection works for that certificate only

### Requirement: Expired sign-in
When the server refuses the token the app SHALL keep all local data and the upload queue, say that signing in again is needed, and go on where it stopped after that.

#### Scenario: Token revoked while uploads wait
- **WHEN** the token is refused while two uploads wait
- **THEN** both stay in the queue and are sent after signing in again

### Requirement: Staying signed in
The server SHALL NOT withdraw a token that was used within the last 90 days because other tokens were issued for the same account.

#### Scenario: Script that signs in for every run
- **WHEN** a script requests a new token a hundred times
- **THEN** the phone's token still works

### Requirement: Signing out
Signing out SHALL remove every document, file and credential from the phone, after a confirmation that names how many uploads and edits have not reached the server.

#### Scenario: Unsent uploads
- **WHEN** a user signs out with three unsent uploads
- **THEN** the confirmation says that three uploads would be lost

### Requirement: Android integration
The app SHALL follow the system's light or dark theme unless the user chose one, keep clear of system bars and the keyboard, go back one step with the system back gesture, accept files shared from other apps, and offer documents to other apps for viewing and sharing without giving them access to anything else.

#### Scenario: Share from another app
- **WHEN** a user shares two PDFs to whitepaper
- **THEN** both are in the upload queue, also without a connection

### Requirement: Overview and navigation
The app SHALL have four main pages: an overview with the number of documents and of documents in the inbox, saved views and document types with their counts; the document list; all tags, correspondents and document types with counts, each opening its documents; and the inbox. Adding documents and the settings SHALL be reachable from each of them. Back SHALL return from any page to the main page it was opened from, then to the overview, then leave the app.

#### Scenario: Working through the inbox
- **WHEN** the user opens a document from the inbox and marks it as done
- **THEN** the app is back in the inbox, which no longer has that document, also without a connection

#### Scenario: Ticked off by mistake
- **WHEN** the user takes a document out of the inbox and chooses "Undo"
- **THEN** the document is in the inbox again

#### Scenario: Shortcut
- **WHEN** the user holds the app's icon and chooses "Scan document"
- **THEN** the camera opens for a new page, also if the app was closed

### Requirement: Screen sizes
Every page SHALL be usable from 320 dp width upwards, in landscape, with the system font enlarged by half, and beside camera holes and gesture bars, without controls being cut off or covered.

#### Scenario: Tall phone with a camera hole
- **WHEN** the app runs on a phone of 420 × 933 dp with a centred camera hole
- **THEN** no text or control is behind the hole or the gesture bar
