# Spec Delta

## Purpose
What the app offers besides the library, the queue and scanning.

## ADDED Requirements

### Requirement: Receipts by QR code
The app SHALL read the QR code of a receipt from a photo. An address in it SHALL be fetched only after the user agreed to its host, and without the server's token or own headers. An Austrian register code SHALL become a memo with date and amounts.

#### Scenario: Code with an address
- **WHEN** the code holds `https://shop.example/r/1`
- **THEN** the app asks before it contacts shop.example, and files the PDF it gets

### Requirement: App lock
With the lock on, the app SHALL show nothing of the library until the phone's owner was recognised, and SHALL lock again after the chosen time in the background. It SHALL be switched on only by somebody who can open it.

#### Scenario: Shortcut while locked
- **WHEN** the scan shortcut is used while the app is locked
- **THEN** the camera opens only after unlocking

### Requirement: Notifications
The app SHALL tell once about each new document and each approaching deadline, only while it is not in front, and without titles while the lock is on.

#### Scenario: Deadline in two days
- **WHEN** the date in the chosen custom field is two days away and three days are set
- **THEN** one notification is shown, and none for the same date later

### Requirement: Several servers
Each server SHALL have a library, queue and settings of its own on the phone. Uploads waiting for a server that is not open SHALL still be sent in the background, and its scheduled backups SHALL still be made, apart from those of the others.

#### Scenario: Change of server
- **WHEN** another server is chosen
- **THEN** the app restarts with its library, and the lock stays on

### Requirement: Own headers
Headers set by the user SHALL be sent to the user's server only, never to another host it redirects to.

#### Scenario: Redirect elsewhere
- **WHEN** the server redirects to another host
- **THEN** the request fails with an explanation

### Requirement: Files waiting for an answer
Files, pictures and receipts for which the app still asks for details SHALL survive the app being closed.

#### Scenario: Closed while asking
- **WHEN** Android ends the app while it asks for the details of a receipt
- **THEN** it asks again at the next start, with the same title, date and labels
