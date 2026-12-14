# Project: whitepaper

whitepaper is a drop-in replacement for [paperless-ngx](https://github.com/paperless-ngx/paperless-ngx):
a self-hosted document archive, written as a single Rust binary with an embedded Preact web UI,
shipped as one small Docker image.

## Goals
1. **100% REST API compatibility** with paperless-ngx for everything an API client (mobile apps,
   scanners, scripts, integrations) uses. Existing apps must work by changing nothing but the server URL.
2. **Much more efficient**: low idle RAM, fast start, fast list/search, small image.
3. **Less bloat**: only features a document archive needs. No Celery/Redis/Postgres/Django stack.
4. **Migratable**: import an existing paperless-ngx instance (incl. IDs) without data loss.

## Non-goals
- Re-implementing paperless-ngx's Angular UI pixel for pixel.
- Multi-process task queues, external brokers, or external DB servers.
- Features outside document management (see `design.md` → "Deliberately dropped").

## Tech stack (latest stable at time of writing, 2026-12-14; re-verify when scaffolding)
| Area | Choice | Version |
|---|---|---|
| Language | Rust (edition 2024, `rust-version` = current stable) | 1.100.1 |
| HTTP | axum, tower-http | 0.8.9, 0.7.1 |
| Async runtime | tokio | 1.54.x |
| DB | SQLite (WAL, FTS5) via sqlx | 0.9.1 |
| Serialization | serde / serde_json | 1.0.x |
| Logging | tracing | 0.1.x |
| Passwords | argon2 | 0.6 |
| Images | image | 0.25.x |
| PDF page ops + searchable-PDF text layer | lopdf | 0.48.0 |
| Neural OCR runtime / pipeline | rten / ocrs (no stable `ort`) | 0.28.0 / 0.14.0 |
| PDF rasterising (non-image pages only) | pdfium-render | 0.9.7 |
| Frontend | Preact + TypeScript + Vite | 11.3.0 / 7.0.2 / 8.4.2 |
| Spec tooling | OpenSpec CLI | 2.4.1 |
| Container base | Debian trixie-slim (pdfium + bundled OCR models) | latest |

Rule: every dependency is pinned to the latest stable release when added.

## Conventions
- Spec-driven: behavior changes go through `openspec/changes/<id>/` (proposal → design → tasks → spec deltas), then are archived into `openspec/specs/`.
- Requirements use RFC 2119 keywords (SHALL/SHOULD/MAY) and every requirement has ≥1 `#### Scenario:`.
- Compatibility is defined by paperless-ngx's published OpenAPI schema; a conformance suite is the source of truth.
- `cargo clippy -D warnings`, `cargo fmt`, `tsc --noEmit`, no `unsafe` without justification.
