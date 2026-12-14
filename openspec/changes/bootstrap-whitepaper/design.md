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
        in image: OCR models (.rten) + pdfium shared library (rasterising non-image PDF pages only)
```

## Key decisions
1. **SQLite only.** One file, no server. WAL mode, single writer connection + read pool. FTS5 for full text (no separate Tantivy index to keep in sync). Postgres is out of scope.
2. **In-process job queue** persisted in a `tasks` table (survives restarts, backs `/api/tasks/`). No Redis/Celery.
3. **Filesystem blob layout**: `originals/`, `archive/`, `thumbnails/` under `PAPERLESS_MEDIA_ROOT`, same filenames/format-string logic as paperless (`PAPERLESS_FILENAME_FORMAT`), so a media dir can be mounted from an existing install.
4. **ID-preserving schema.** Integer PKs mirror paperless-ngx model IDs so clients caching IDs and the migrator stay consistent.
5. **Compat layer is data-driven.** Route + serializer shapes are checked against the upstream OpenAPI schema (`/api/schema/`) in CI: every upstream path/method/field must exist (or be explicitly listed in `compat-exceptions.md` with reason). Unknown query filters are never errors if upstream accepts them.
6. **OCR: local neural OCR, in-process, fully offline.** Text detection + recognition models (ONNX, loaded directly by `rten`) run on the CPU through `rten` (pure Rust, stable) using the `ocrs` pipeline and its models by default; no Python, no C++ runtime, no network calls, no cloud. Inference runs in an on-demand **worker process** (the same binary, `ocr-worker`) that exits when idle, which keeps the server small, isolates crashes, and needs no external OCR binary. Every image (and every page of a scanned PDF) is converted into a **searchable PDF archive copy**: the page image plus an invisible text layer positioned from detected word boxes (written with `lopdf`). Born-digital PDFs with a usable text layer skip OCR. An `Ocr` trait keeps the engine swappable. Image *identification* means text, layout and word boxes; assigning correspondent/type/tags from that text is the matching engine's job (see ingestion), there is no separate image-classification model.
   - Why `rten`, not `ort`/ONNX Runtime: `ort` has no stable release (2.0.0-rc only) and links a large C++ runtime; `rten` is stable, pure Rust and small. Models are the upstream `text-detection.onnx` / `text-recognition.onnx` (~12 MB total) and are loaded as-is (no conversion step).
   - Scanned PDFs: extract the embedded page image directly (covers most scans, no rasteriser needed); only pages without a single embedded image (vector/mixed) are rasterised with pdfium.
   - Known limits to verify with a benchmark corpus: language coverage beyond the default Latin-script models (extra languages ship as model packs), handwriting, and CPU time per page.
7. **Frontend**: Preact 11 + TypeScript, Vite build, hand-rolled tiny router/state (signals), no UI framework. Talks only to the public compat API (dogfooding it). Embedded into the binary; target ≤ 150 KB gz initial JS.
8. **Auth**: argon2id hashes; tokens are random 40-hex like paperless; sessions via signed cookie for the SPA. Optional OIDC is a later change, not v1.
9. **Config**: accept the commonly used `PAPERLESS_*` env vars (URL, SECRET_KEY, OCR_LANGUAGE, CONSUMPTION_DIR, DATA_DIR, MEDIA_ROOT, TIME_ZONE, ADMIN_USER/PASSWORD, FILENAME_FORMAT, CONSUMER_*, …) plus `WHITEPAPER_*` aliases. Unknown/unsupported vars log a warning, never crash.

## Kept deliberately (looks like bloat, is needed)
1. **Stub endpoints for dropped features.** Every upstream route stays, returning schema-valid empty/neutral data. Cost is accepted; each stub is covered by the conformance suite so clients never 404.
2. **`auto` matching classifier.** Implemented in pure Rust (TF-IDF features + a small linear/naive-Bayes model), trained in-process from already-tagged documents, model persisted in SQLite, retrained in the background after relevant changes. No Python, sklearn, or external ML runtime.
3. **PDF page operations** (`merge`, `split`, `rotate`, `delete_pages`) are fully implemented, not stubbed. Library: `lopdf` (pure Rust, 0.48.0). Originals are never overwritten in place; results are new files/documents, matching upstream semantics.
4. **Bundled neural OCR models in the image.** OCR is required and local-AI based (see decision 6). Models add tens of MB, which is accepted. Tesseract is no longer a dependency. The image-size budget is a measured target verified in the first Docker build (task 1.4) and revised from data. A distroless/Debian-slim base is chosen by that measurement (pdfium is the only native library).

## Deliberately dropped (bloat)
Redis/Celery/Flower, Postgres/MariaDB, ASN barcode & separator-page splitting (maybe later), mail-rule engine (v1: none; Mail endpoints return empty/compatible stubs), workflows engine beyond simple consumption-time rules (endpoints exist, return stored objects), social login, 2FA/WebAuthn (v1), PDF/A archive guarantees, translations beyond English (UI), generative AI/LLM features (local neural OCR is core, see decision 6), tour/dashboard widgets.

**Deferred (later change, on request):** Prometheus `/metrics` and per-stage tracing spans, JSON logging, `cargo audit`/`cargo deny`/`npm audit` CI gates, signed/reproducible images, direct database import, extra CLI commands (`check`, standalone `backup`, separate importer aliases), remote-user and auto-login auth.
Dropped features still keep their **API routes** so clients don't 404; they return valid empty/neutral data.

## Compatibility strategy
1. Target: paperless-ngx **3.6.0 / API v10** (released 2026-12-11; verified against `docs/api.md`, `src/paperless/urls.py`, the DRF serializers and the exporter in that tag). v10 is the default when no version is sent; v9 shapes are still served for older clients.
2. Generate conformance tests: for each path/method, assert status codes, field presence/types, pagination envelope.
3. Smoke-test with real clients (Paperless Mobile, Swift Paperless, `paperless-cli`/`pngx` tools, Home Assistant integration) against a seeded instance.
4. Run paperless-ngx's own `src/documents/tests` API tests against whitepaper via an adapter where feasible.

## Risks
| Risk | Mitigation |
|---|---|
| Undocumented client expectations | Real-client smoke tests; log unknown routes at WARN to find gaps |
| Neural OCR (rten/ocrs) weaker than Tesseract/ocrmypdf on multilingual, handwriting or low-quality scans | Spike + benchmark corpus in task 4.3b before building on it; `Ocr` trait allows swapping the engine; `PAPERLESS_OCR_MODE=skip` |
| Permissions model complexity (`set_permissions`, owner, view/change per user/group) | Implement fully in `auth` early; it shapes every query |
| Schema drift as upstream evolves | Scheduled CI job diffing upstream schema |
