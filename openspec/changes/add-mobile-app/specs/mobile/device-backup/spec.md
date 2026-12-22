# Spec Delta

## Purpose
A backup of the archive made by the phone alone, independent of the server and restorable without it.

## ADDED Requirements

### Requirement: Backup file
The app SHALL write everything it holds (metadata, text, files, thumbnails, unsent uploads) into one file at a place the user picks, without a connection. It SHALL read the file back and verify it before reporting success, and SHALL say how many documents were included without a file. The file SHALL NOT contain the API token.

#### Scenario: Backup offline
- **WHEN** the user backs up in airplane mode
- **THEN** a verified backup file exists, and the result names the number of documents and files in it

### Requirement: Encryption
A backup SHALL be encrypted when the user sets a passphrase. A wrong passphrase SHALL be reported as such and change nothing.

#### Scenario: Wrong passphrase
- **WHEN** a restore is tried with the wrong passphrase
- **THEN** the app says so and the library is unchanged

### Requirement: Scheduled backup
The app SHALL offer daily or weekly backups into a folder the user picks, keeping a chosen number and removing only older files it wrote itself, and SHALL show when the last one succeeded or why it failed.

#### Scenario: Folder gone
- **WHEN** the folder was removed
- **THEN** the backup page shows the failure and earlier success, and nothing else is affected

### Requirement: Restore
The app SHALL restore a backup with or without a server, replacing the local library only after the whole file was read and verified. Restored documents SHALL be viewable without signing in.

#### Scenario: New phone, no server
- **WHEN** the user restores a backup on a newly installed app
- **THEN** all its documents can be searched and read without a server
