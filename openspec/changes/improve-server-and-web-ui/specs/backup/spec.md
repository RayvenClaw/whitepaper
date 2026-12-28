# Spec Delta

## ADDED Requirements

### Requirement: Every scheduled day
A scheduled backup SHALL run once on each of its days in the time zone of the server, also when clocks are put forward or back over its time. The API SHALL tell the server's time and the next backup.

#### Scenario: Clocks put forward
- **WHEN** the backup is set to 2:30 and clocks go from 2:00 to 3:00
- **THEN** it runs at 3:30 summer time

### Requirement: Interrupted backups
A backup that was running when the server stopped SHALL be recorded as failed. A scheduled one SHALL be made up for on the same day, once.

#### Scenario: Restart at night
- **WHEN** the server is restarted while the scheduled backup runs
- **THEN** another one starts after that, and the history shows both

### Requirement: Failures are seen
The menu of the web UI SHALL show administrators that the last backup failed or was incomplete.

#### Scenario: Full disk
- **WHEN** the last backup failed and an administrator opens any page
- **THEN** there is a mark beside *Backup* in the menu

### Requirement: Files and database belong together
Every document in a local backup SHALL have its files there under the names the database of the backup has for them, also if they were renamed while it was made. What a file's checksum says SHALL be what was stored.

#### Scenario: Renamed during a backup
- **WHEN** a document gets another title, and so another file name, after the database was copied
- **THEN** the restored server finds its file

### Requirement: Missing files are said
If files of documents are missing on the server, a backup SHALL be made of everything else, and its entry in the history SHALL be incomplete and name the documents.

#### Scenario: Lost file
- **WHEN** the file of document 3 is gone and a backup is made
- **THEN** the history says that the backup is there and that the file of #3 is missing

### Requirement: Only whole backups are kept
A local backup that cannot be read back SHALL be removed and not count as one of those to keep. What is left of one that was broken off SHALL be removed with a later one. The check SHALL NOT need memory for the
database, and SHALL NOT put any of it unencrypted beside the backups.

#### Scenario: Large archive in a small container
- **WHEN** the database has 2 GB and `/tmp` is in memory
- **THEN** the check needs disk space in the data directory, and no more memory than usual

### Requirement: Failed backups are told
Superusers SHALL learn that the last backup failed or is not complete without opening the page for backups: on the dashboard, and in the app once for each.

#### Scenario: Full disk
- **WHEN** the backup of the night fails
- **THEN** the dashboard says so with the reason, and the app shows a notice after its next sync

### Requirement: One backup cannot hold up the others
A backup to a Proxmox Backup Server SHALL be given up after 24 hours.

#### Scenario: Server that stops answering
- **WHEN** the client hangs in the middle of a backup
- **THEN** the backup counts as failed, and later ones start again
