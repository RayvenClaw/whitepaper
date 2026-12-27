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
| DB | SQLite (WAL, FTS5) via rusqlite | 0.44.0 |
| Serialization | serde / serde_json | 1.0.x |
| Logging | tracing | 0.1.x |
| Passwords | argon2 | 0.6 |
| Images | image | 0.25.x |
| PDF page ops + searchable-PDF text layer | lopdf | 0.48.0 |
| OCR | Tesseract (system package, LSTM engine, `deu`+`eng` data) | 5.5.0 |
| PDF rasterising (non-image pages only) | pdfium-render | 0.9.7 |
| Frontend | Preact + TypeScript + Vite | 11.3.0 / 7.0.2 / 8.4.2 |
| Spec tooling | OpenSpec CLI | 2.4.1 |
| Container base | Debian trixie-slim (Tesseract + pdfium) | latest |

Rule: every dependency is pinned to the latest stable release when added.

## Rule: the app can do what the web UI can
Everything that works in the web UI SHALL work in the mobile app and be possible to do from there. A change that adds
something to the web UI brings it to the app in the same change; it is not done before.

- **Checked by itself**: `cd frontend && npm test` (`src/parity.test.ts`) compares both sources: every request the web UI
  makes, every page, setting, column, filter and bulk action. It fails until the app has it. CI runs it before an image is published.
- **How**: most things need a `Board` in `mobile/app/src/ctl/` (see `panel.rs`), its name in `mobile/parity.json`, and a step in
  `mobile/app/tests/manage.rs` that uses it.
- **The only exceptions** are what is about a browser's window itself, such as the width of the page. They stand in
  `mobile/parity.json` with their reason. "Later", "too much work" and "rarely used" are none.
- **Paired phones**: the port for paired phones (`src/phone.rs`, `allowed`) stays as narrow as it is. What it does not serve, the app
  asks for at the server's ordinary address (`Engine::ask_home`), at home or over the VPN. Never widen the port to satisfy this rule.

## Conventions
- Spec-driven: behavior changes go through `openspec/changes/<id>/` (proposal → design → tasks → spec deltas), then are archived into `openspec/specs/`.
- Requirements use RFC 2119 keywords (SHALL/SHOULD/MAY) and every requirement has ≥1 `#### Scenario:`.
- Compatibility is defined by paperless-ngx's published OpenAPI schema; a conformance suite is the source of truth.
- `cargo clippy -D warnings`, `cargo fmt`, `tsc --noEmit`, no `unsafe` without justification.
