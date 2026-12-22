# Spec Delta

## Purpose
The copy of the archive on the phone: what is kept, how it follows the server, and what works without a connection.

## ADDED Requirements

### Requirement: Library on the device
The app SHALL keep the metadata, recognised text and thumbnails of every document the account may view. Files SHALL be kept according to a setting: every document (default) or only opened and marked ones. Listing, sorting, filtering by tag, correspondent and type, and full-text search SHALL work without a connection.

#### Scenario: Airplane mode
- **WHEN** the phone is offline and the user searches for a word that occurs only in the text of a document
- **THEN** the document is found and opens

### Requirement: Viewing
The app SHALL show PDF, image and text documents itself, page by page, with zoom. A document whose file is not on the phone SHALL say so while offline and be fetched and shown when online.

#### Scenario: File not kept
- **WHEN** the user opens a document without a local file while offline
- **THEN** the app says the file is not on this phone, and still shows its details and text

### Requirement: Following the server
A sync SHALL bring in new, changed and removed documents and changed files. It SHALL run when the app opens, when a connection returns, on request, and periodically in the background. An interrupted sync SHALL leave the library consistent and resume downloads. Files SHALL be verified against the server's checksum where it provides one.

#### Scenario: Interrupted download
- **WHEN** the connection drops in the middle of a file
- **THEN** no damaged file is shown, and the next sync continues the download

### Requirement: Protection against mass removal
When a sync would remove more than ten documents and more than a fifth of the library, the app SHALL remove nothing until the user decides.

#### Scenario: Server started with an empty database
- **WHEN** the server suddenly has none of 400 documents
- **THEN** the phone keeps all 400 and asks whether to keep or remove them

### Requirement: Data usage
Automatic file downloads SHALL use only unmetered connections unless the user allows others, and SHALL stop while less than 500 MB of storage is free. Metadata, uploads and files the user opens MAY use any connection.

#### Scenario: Mobile data
- **WHEN** a sync runs on mobile data with default settings
- **THEN** metadata is updated, uploads are sent, and no files are downloaded

### Requirement: Offline edits
Title, date, correspondent, type, tags, notes and deletion SHALL be editable offline, visible at once, and sent later in order. Only changed fields SHALL be sent, and tags as additions and removals, so changes made elsewhere to other fields or tags survive. An edit the server refuses SHALL be reported and the server's state shown.

#### Scenario: Edited in two places
- **WHEN** the user adds a tag offline while someone else changes the title on the server
- **THEN** after the sync the document has both changes

### Requirement: New labels
Where a tag, correspondent or type is chosen, the app SHALL offer to create one with the typed name when none has it. Creating needs a connection, and the app SHALL say so when there is none.

#### Scenario: Tag that does not exist
- **WHEN** the user types an unknown tag name while connected and chooses to create it
- **THEN** the tag exists on the server and is selected for the document

### Requirement: Saved views offline
The app SHALL offer the account's saved views and apply them without a connection, selecting the same documents in the same order as the server. A view with a condition only the server can evaluate SHALL be shown as not available and SHALL NOT show other documents instead.

#### Scenario: View with a custom field condition
- **WHEN** the user taps a view that has a custom field condition
- **THEN** the app says that only the web interface can apply it, and the list stays as it is

### Requirement: One failure does not stop the rest
When the server fails for a single edit, upload, task or file, the sync SHALL go on with everything else, keep what failed in order for the next time, and report the failure.

#### Scenario: Unreadable file on the server
- **WHEN** the server answers with an error for one file
- **THEN** all other files are downloaded and the next sync asks for that file again

### Requirement: Full storage
The app SHALL keep a small reserve with which the library stays readable, and small edits possible, when the phone has no free space left. When the library cannot be opened, the app SHALL say why, delete nothing, and offer to try again.

#### Scenario: No space left
- **WHEN** another app has used up all storage and the user opens whitepaper
- **THEN** the documents on the phone can be listed, searched and read
