# Design

## Architecture
```
 ┌────────────────────────── whitepaper (one process) ──────────────────────────┐
 │ axum router ── compat API layer (/api/**, /api/schema) ── services           │
 │      │                                                      │                │
 │      ├─ static SPA (rust-embed, gzip/br precompressed)      ├─ SQLite (WAL)  │
 │      │                                                      │   + FTS5       │
 │      └─ auth middleware (token/basic/session)               ├─ blob store    │
 │                                                             │   (filesystem) │
 │ in-process job queue (tokio, persisted in SQLite) ─ workers:│                │
 │   consume-dir watcher → extract/OCR → thumbnail → index → match → store      │
 └──────────────────────────────────────────────────────────────────────────────┘
        external binaries in image only: tesseract (OCR), optional ghostscript/pdfium for rasterising
```

## Key decisions
1. **SQLite only.** One file, no server. WAL mode, single writer connection + read pool. FTS5 for full text (no separate Tantivy index to keep in sync). Postgres is out of scope.
2. **In-process job queue** persisted in a `tasks` table (survives restarts, backs `/api/tasks/`). No Redis/Celery.
3. **Filesystem blob layout**: `originals/`, `archive/`, `thumbnails/` under `PAPERLESS_MEDIA_ROOT`, same filenames/format-string logic as paperless (`PAPERLESS_FILENAME_FORMAT`), so a media dir can be mounted from an existing install.
4. **ID-preserving schema.** Integer PKs mirror paperless-ngx model IDs so clients caching IDs and the migrator stay consistent.
5. **Compat layer is data-driven.** Route + serializer shapes are checked against the upstream OpenAPI schema (`/api/schema/`) in CI: every upstream path/method/field must exist (or be explicitly listed in `compat-exceptions.md` with reason). Unknown query filters are never errors if upstream accepts them.
6. **OCR**: use embedded PDF text layer first; fall back to `tesseract` subprocess (languages from `PAPERLESS_OCR_LANGUAGE`). Archive version = original unless OCR produced a searchable PDF (`ocrmypdf`-free: rasterise → tesseract `pdf` output → merge). Pure-Rust OCR is not mature enough; an `Ocr` trait keeps this swappable.
7. **Frontend**: Preact 11 + TypeScript, Vite build, hand-rolled tiny router/state (signals), no UI framework. Talks only to the public compat API (dogfooding it). Embedded into the binary; target ≤ 150 KB gz initial JS.
8. **Auth**: argon2id hashes; tokens are random 40-hex like paperless; sessions via signed cookie for the SPA. Optional OIDC is a later change, not v1.
9. **Config**: accept the commonly used `PAPERLESS_*` env vars (URL, SECRET_KEY, OCR_LANGUAGE, CONSUMPTION_DIR, DATA_DIR, MEDIA_ROOT, TIME_ZONE, ADMIN_USER/PASSWORD, FILENAME_FORMAT, CONSUMER_*, …) plus `WHITEPAPER_*` aliases. Unknown/unsupported vars log a warning, never crash.

## Kept deliberately (looks like bloat, is needed)
1. **Stub endpoints for dropped features.** Every upstream route stays, returning schema-valid empty/neutral data. Cost is accepted; each stub is covered by the conformance suite so clients never 404.
2. **`auto` matching classifier.** Implemented in pure Rust (TF-IDF features + a small linear/naive-Bayes model), trained in-process from already-tagged documents, model persisted in SQLite, retrained in the background after relevant changes. No Python, sklearn, or external ML runtime.
3. **PDF page operations** (`merge`, `split`, `rotate`, `delete_pages`) are fully implemented, not stubbed. Library: `lopdf` (pure Rust, 0.48.0). Originals are never overwritten in place; results are new files/documents, matching upstream semantics.
4. **Tesseract in the image.** OCR is required. The image-size budget is treated as a measured target: it is verified in the first Docker build (task 1.4) and the number in `performance` is revised from measured data if Debian trixie-slim + tesseract cannot meet it. Base-image choice (Debian vs Alpine) is decided by that measurement, not assumed.

## Deliberately dropped (bloat)
Redis/Celery/Flower, Postgres/MariaDB, ASN barcode & separator-page splitting (maybe later), mail-rule engine (v1: none; Mail endpoints return empty/compatible stubs), workflows engine beyond simple consumption-time rules (endpoints exist, return stored objects), social login, 2FA/WebAuthn (v1), PDF/A archive guarantees, translations beyond English (UI), AI/LLM features, tour/dashboard widgets.

**Deferred (later change, on request):** Prometheus `/metrics` and per-stage tracing spans, JSON logging, `cargo audit`/`cargo deny`/`npm audit` CI gates, signed/reproducible images, direct database import, extra CLI commands (`check`, standalone `backup`, separate importer aliases), remote-user and auto-login auth.
Dropped features still keep their **API routes** so clients don't 404; they return valid empty/neutral data.

## Compatibility strategy
1. Pull the schema of the latest paperless-ngx stable; record target `X-Api-Version` (max supported version negotiated via `Accept: application/json; version=N`).
2. Generate conformance tests: for each path/method, assert status codes, field presence/types, pagination envelope.
3. Smoke-test with real clients (Paperless Mobile, Swift Paperless, `paperless-cli`/`pngx` tools, Home Assistant integration) against a seeded instance.
4. Run paperless-ngx's own `src/documents/tests` API tests against whitepaper via an adapter where feasible.

## Risks
| Risk | Mitigation |
|---|---|
| Undocumented client expectations | Real-client smoke tests; log unknown routes at WARN to find gaps |
| OCR quality/speed vs. ocrmypdf | Bench on a corpus; allow `PAPERLESS_OCR_MODE=skip` |
| Permissions model complexity (`set_permissions`, owner, view/change per user/group) | Implement fully in `auth` early; it shapes every query |
| Schema drift as upstream evolves | Scheduled CI job diffing upstream schema |
