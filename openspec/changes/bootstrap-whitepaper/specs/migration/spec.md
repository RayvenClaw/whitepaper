## ADDED Requirements

### Requirement: Import paperless-ngx exports
`import <dir>` SHALL import a paperless-ngx `document_exporter` bundle (`manifest.json` plus files, with or without `--split-manifest`/`--zip`), preserving primary keys, timestamps, owners, permissions, notes, custom fields, saved views, share links, and checksums, and SHALL verify file hashes.

#### Scenario: Round trip
- **WHEN** an export of 10 000 documents is imported
- **THEN** all IDs, tags, and metadata match, and `/api/documents/` returns the same set

#### Scenario: Corrupt file
- **WHEN** a file's checksum mismatches
- **THEN** the importer reports it and (unless `--force`) aborts before committing

### Requirement: Export
`export <dir>` SHALL produce a Django-fixture style bundle (`manifest.json` + files) importable by whitepaper; compatibility with paperless-ngx's own importer is best effort for the shared subset of models.

#### Scenario: Escape hatch
- **WHEN** a user exports from whitepaper
- **THEN** documents and metadata are recoverable without whitepaper

### Requirement: Password continuity
Upstream password hashes (Django PBKDF2/argon2) SHALL be verified and transparently upgraded to argon2id on first login, so users sign in with their existing credentials. API tokens are not part of paperless-ngx exporter bundles; clients re-authenticate via `POST /api/token/`.

#### Scenario: Login after migration
- **WHEN** a migrated user signs in with their old password
- **THEN** authentication succeeds and the stored hash becomes argon2id

#### Scenario: Phone app after migration
- **WHEN** a phone app with a pre-migration token calls the API
- **THEN** it receives 401 and the user signs in again with the same username and password

### Requirement: Permissions and file versions
The importer SHALL map Django permission pks and guardian object permissions (view/change for users and groups) onto whitepaper's permission model, import `documents.uisettings`, keep trashed documents trashed, and collapse paperless-ngx 3.x file versions into one document per root using the newest version's file and text.

#### Scenario: Shared document
- **WHEN** an exported document has a view grant for user 2
- **THEN** user 2 can view it after import and others cannot
