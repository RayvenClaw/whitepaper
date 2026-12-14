## ADDED Requirements

### Requirement: Single binary, single container
The project SHALL build one Rust binary (frontend embedded) and one multi-arch (amd64, arm64) Docker image exposing port 8000, running as non-root, with `/usr/src/paperless/{data,media,consume}` as volumes for drop-in mounting.

#### Scenario: Quick start
- **WHEN** `docker run -p 8000:8000 -v data:/usr/src/paperless/data whitepaper`
- **THEN** the UI is reachable and the admin password is logged

### Requirement: Configuration
Configuration SHALL be via environment variables (`PAPERLESS_*` accepted, `WHITEPAPER_*` aliases) and optionally `/api/config/`; invalid values SHALL fail startup with a precise message.

#### Scenario: Bad value
- **WHEN** `PAPERLESS_OCR_MODE=banana`
- **THEN** startup exits non-zero naming the variable and allowed values

### Requirement: Health and operations
The server SHALL expose `/api/status/` (paperless-compatible), a lightweight `/healthz`, structured logs (`tracing`, JSON optional), graceful shutdown, and CLI subcommands: `serve`, `createsuperuser`, `document_index reindex`, `document_exporter`, `document_importer`, `import-paperless`, `check`.

#### Scenario: Graceful stop
- **WHEN** SIGTERM is received during an ingestion
- **THEN** in-flight work finishes or is safely re-queued within 30 s

### Requirement: Data safety
SQLite SHALL run in WAL with periodic checkpoint; a `backup` command SHALL produce a consistent snapshot; schema migrations SHALL be forward-only, versioned, and run automatically with a pre-migration backup.

#### Scenario: Upgrade
- **WHEN** a newer image starts on an older database
- **THEN** a backup is taken, migrations apply, and the app starts

### Requirement: Supply chain
Dependencies SHALL be pinned to latest stable; CI SHALL run `cargo audit`/`cargo deny` and `npm audit`; images SHALL be reproducibly built and signed.

#### Scenario: Vulnerable dependency
- **WHEN** an advisory affects a dependency
- **THEN** CI fails
