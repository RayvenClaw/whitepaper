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
The server SHALL expose `/api/status/` (paperless-compatible), a lightweight `/healthz`, plain-text logs (`tracing`), graceful shutdown, and exactly these CLI subcommands: `serve`, `import <dir>`, `export <dir>`, `reindex`, `user create|passwd|reset-mfa`, `backup run|list|verify|key`, and `restore`. `import` SHALL read a paperless-ngx exporter bundle (also whitepaper's own export format).

#### Scenario: Graceful stop
- **WHEN** SIGTERM is received during an ingestion
- **THEN** in-flight work finishes or is safely re-queued within 30 s

### Requirement: Data safety
SQLite SHALL run in WAL with periodic checkpoint; schema migrations SHALL be forward-only, versioned, and run automatically after an automatic pre-migration snapshot of the database. Users wanting a backup use `export`.

#### Scenario: Upgrade
- **WHEN** a newer image starts on an older database
- **THEN** a backup is taken, migrations apply, and the app starts

### Requirement: Dependency freshness
Dependencies SHALL be pinned to the latest stable release when added.

#### Scenario: New dependency
- **WHEN** a dependency is added
- **THEN** its version is the latest stable at that time
