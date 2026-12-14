## ADDED Requirements

### Requirement: Consistent snapshots
A backup SHALL contain a transactionally consistent copy of the database taken while the server keeps running (`VACUUM INTO`), checked with `PRAGMA integrity_check`, together with the original, archive and (optionally) thumbnail files, and a manifest with the application version, schema version, document count and checksums.

#### Scenario: Backup during activity
- **WHEN** documents are uploaded while a backup runs
- **THEN** the backup's database opens cleanly, passes the integrity check, and every file it references is present in the backup or the run reports the discrepancy

### Requirement: Local archives
When the local target is enabled, the server SHALL write a `tar.zst` archive into the configured directory (default `<data>/backups`), optionally encrypted with a passphrase (age, scrypt; extension `.age`), SHALL read it back and verify every file against the manifest before reporting success, SHALL write a `.sha256` file next to it, and SHALL keep only the newest N archives.

#### Scenario: Encrypted archive
- **WHEN** a passphrase is configured and a backup runs
- **THEN** the archive on disk contains no plaintext database or document content, cannot be opened without the passphrase, and verifies with it

#### Scenario: Corruption detected
- **WHEN** one byte of an archive is changed
- **THEN** verification reports the archive as damaged

#### Scenario: Retention
- **WHEN** more than `keep_last` archives exist after a run
- **THEN** the oldest archives and their checksum files are removed

### Requirement: Proxmox Backup Server target
When enabled, the server SHALL back up to a Proxmox Backup Server using `proxmox-backup-client` (database snapshot as `whitepaper-db.pxar`, media directory as `whitepaper-media.pxar`, configurable backup ID and namespace, metadata change detection for fast incremental runs).

#### Scenario: Pinned certificate
- **WHEN** the administrator configures a repository
- **THEN** the SHA-256 certificate fingerprint must be entered manually and is validated; an unknown certificate is never accepted automatically

#### Scenario: Credentials
- **WHEN** a password or API-token secret is supplied through the environment, a `_FILE` variable or the settings page
- **THEN** it is used for backups and is never returned by the API

#### Scenario: Wrong fingerprint
- **WHEN** the configured fingerprint does not match the server's certificate
- **THEN** the connection test and backups fail with a message pointing at the fingerprint, and nothing is uploaded

#### Scenario: Malformed fingerprint
- **WHEN** the fingerprint setting is not 32 colon-separated hex bytes
- **THEN** saving the settings is refused

#### Scenario: Plain snapshot
- **WHEN** a backup runs with encryption off
- **THEN** a snapshot `host/<backup-id>/<time>` appears on the server with both archives

### Requirement: Proxmox client-side encryption
The server SHALL support Proxmox client-side encryption: creating a key or importing an existing key file, and encrypting every snapshot with it when encryption is enabled. Snapshot listings SHALL show whether a snapshot is encrypted.

#### Scenario: Key handling
- **WHEN** a key is created
- **THEN** it is stored with mode 0600 (no password, so scheduled runs are unattended), shown in full exactly once with a warning, downloadable by administrators, and a second key is refused while one exists

#### Scenario: Master key
- **WHEN** an RSA master public key is configured
- **THEN** a recovery copy of the encryption key is stored, encrypted to it, with each snapshot

#### Scenario: Encrypted snapshot
- **WHEN** encryption is enabled and a backup runs
- **THEN** the server stores the snapshot's data as encrypted with the key's fingerprint and the snapshot list marks it encrypted

#### Scenario: Restore needs the key
- **WHEN** an encrypted snapshot is restored without the key file
- **THEN** the restore fails with a "missing key" message and leaves no partial data

#### Scenario: Pruning
- **WHEN** server-side pruning is enabled with keep rules
- **THEN** after each backup old snapshots are pruned, and a missing privilege is reported as a prune error without failing the backup

### Requirement: Scheduling, history and administration
Backups SHALL run on a configurable schedule (time of day, optional weekdays) and on demand from the API, the settings page, or the CLI; only one backup SHALL run at a time; each run SHALL be recorded with per-target outcome and error text; only superusers SHALL be able to read or change backup settings or download backups; local archive names SHALL be validated against the real directory listing.

#### Scenario: Scheduled run
- **WHEN** the scheduled time of day has passed and no scheduled run happened today
- **THEN** a backup starts automatically, and does not start again that day

#### Scenario: Not an administrator
- **WHEN** a non-superuser calls a backup endpoint
- **THEN** the server answers 403

#### Scenario: Path traversal
- **WHEN** a download is requested for a name that is not a listed archive
- **THEN** the server answers 404

### Requirement: Offline restore
`whitepaper restore` SHALL restore a local archive (with passphrase when encrypted) or a Proxmox snapshot (with repository, fingerprint, credentials and, if encrypted, the key file) into an empty directory as `data/` and `media/`, verify the database with the integrity check, refuse to overwrite existing data without `--force`, refuse unverified archives, and remove partial results after a failed restore.

#### Scenario: Round trip
- **WHEN** a backup is restored and the server is started on the restored directories
- **THEN** all documents, their original files (byte-identical), thumbnails and search results are present
