# Change: Bootstrap whitepaper (paperless-ngx replacement)

## Why
paperless-ngx is capable but heavy: Python/Django, Celery, Redis, a separate DB, hundreds of MB of
image, high idle memory, slow cold start, and a large feature surface most users never touch.
Its REST API, however, has become a de-facto standard used by mobile apps (Paperless Mobile,
Swift Paperless, scanner apps), Home Assistant, n8n, CLI tools, and scanner/MFP upload scripts.
whitepaper keeps that API and replaces everything behind it with a lean Rust implementation.

## What Changes
- **NEW** `api-compat`: paperless-ngx-compatible REST API (routes, JSON shapes, pagination, filters, versioning headers, errors).
- **NEW** `auth`: token / basic / session auth, users, groups, object-level permissions.
- **NEW** `documents`: storage, metadata, notes, history, share links, trash, bulk edit.
- **NEW** `ingestion`: upload endpoint, consume-directory watcher, OCR/text extraction, thumbnails, tasks.
- **NEW** `entities`: tags, correspondents, document types, storage paths, custom fields, saved views, matching rules.
- **NEW** `search`: full-text and filtered search, autocomplete, more-like-this.
- **NEW** `web-ui`: Preact/TypeScript SPA embedded in the binary.
- **NEW** `deployment`: single static-ish binary, one Docker image, env-var configuration compatible with `PAPERLESS_*`.
- **NEW** `migration`: import from a paperless-ngx exporter bundle, preserving IDs.
- **NEW** `backup`: consistent snapshots to local archives (optionally encrypted) and to a Proxmox Backup Server with pinned certificate fingerprint and client-side encryption; scheduling, verification, offline restore.
- **NEW** `performance`: measurable efficiency budgets.

## Impact
- Greenfield repository; no existing specs affected.
- Affected clients: none must change (that is the point).
- Risk: compatibility drift → mitigated by a schema-driven conformance suite and real-client smoke tests (see design.md).
