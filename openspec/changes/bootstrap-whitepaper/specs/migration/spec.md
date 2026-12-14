## ADDED Requirements

### Requirement: Import paperless-ngx exports
`import-paperless <dir>` SHALL import a `document_exporter` bundle (`manifest.json` plus files, with or without `--split-manifest`/`--zip`), preserving primary keys, timestamps, owners, permissions, notes, custom fields, saved views, share links, and checksums, and SHALL verify file hashes.

#### Scenario: Round trip
- **WHEN** an export of 10 000 documents is imported
- **THEN** all IDs, tags, and metadata match, and `/api/documents/` returns the same set

#### Scenario: Corrupt file
- **WHEN** a file's checksum mismatches
- **THEN** the importer reports it and (unless `--force`) aborts before committing

### Requirement: Export
`document_exporter` SHALL produce a bundle importable by whitepaper and, for the shared subset of models, by paperless-ngx.

#### Scenario: Escape hatch
- **WHEN** a user exports from whitepaper
- **THEN** documents and metadata are recoverable without whitepaper

### Requirement: Direct import from database (optional)
The importer SHALL, as an optional mode, read directly from a paperless-ngx SQLite/Postgres database plus media dir to avoid the export step.

#### Scenario: Live migration
- **WHEN** pointed at a stopped instance's data
- **THEN** it imports equivalently to the export route

### Requirement: Password and token continuity
Where upstream password hashes (PBKDF2/argon2) are importable they SHALL be verified and transparently upgraded to argon2id on first login; API tokens SHALL be carried over so existing apps stay logged in.

#### Scenario: App stays logged in
- **WHEN** a phone app with a pre-migration token calls the API after migration
- **THEN** it is still authenticated
