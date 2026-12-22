# Spec Delta

## Purpose
Getting files from the phone to the server exactly once, whatever happens to the connection, the app or the phone.

## ADDED Requirements

### Requirement: Durable queue
A file added to the queue SHALL be copied into the app before the app reports it as queued, survive app and phone restarts, and stay until the server has stored the document or the user removes it. Queued files SHALL be viewable.

#### Scenario: Phone restarted
- **WHEN** a scan is queued offline and the phone is restarted
- **THEN** the scan is still queued and is sent once there is a connection

### Requirement: Automatic sending
Queued files SHALL be sent without user action once a connection exists, also while the app is closed. Temporary failures SHALL be retried with growing pauses; a file the server refuses SHALL be marked failed with the server's reason and not be retried on its own.

#### Scenario: Unsupported file
- **WHEN** the server answers that the file type is not supported
- **THEN** the upload is shown as failed with that reason, and the other uploads go on

### Requirement: No duplicates
When it is unknown whether an earlier attempt reached the server, the app SHALL check for the document or its running task before sending again.

#### Scenario: Connection lost after sending
- **WHEN** the server stored the file but the answer was lost
- **THEN** the next attempt recognises the stored document and does not upload the file again

### Requirement: Visible progress
The app SHALL show for every upload whether it waits, is being sent, is processed by the server, is done or failed, and SHALL open the finished document.

#### Scenario: Finished
- **WHEN** the server finished processing
- **THEN** the upload is shown as done and opens the new document

### Requirement: Known details
A scan MAY be given a title, date, correspondent, document type and tags before it is queued; these SHALL reach the server with the file, however much later it is sent.

#### Scenario: Scan filed offline
- **WHEN** the user sets a correspondent for a scan offline and it is sent the next day
- **THEN** the new document has that correspondent
