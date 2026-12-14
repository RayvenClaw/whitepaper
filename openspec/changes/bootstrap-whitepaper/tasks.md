# Tasks

## 0. Spec & tooling
- [ ] 0.1 Install OpenSpec CLI 2.4.1, `openspec init`, `openspec validate bootstrap-whitepaper --strict`
- [ ] 0.2 Fetch paperless-ngx latest stable OpenAPI schema; record target API version; create `compat-exceptions.md`
- [ ] 0.3 Verify all pinned versions in `project.md` against registries

## 1. Scaffold
- [ ] 1.1 Cargo workspace: `whitepaper-server`, `-core`, `-db`, `-ingest`, `-cli`
- [ ] 1.2 `frontend/` Vite + Preact + TS; embed build via rust-embed
- [ ] 1.3 CI: fmt, clippy, test, frontend typecheck/build/size budget
- [ ] 1.4 Dockerfile (multi-stage, trixie-slim, bundled OCR models, pdfium), compose example; measure compressed size, compare Debian vs Alpine, update the budget in `performance` from data

## 2. Core
- [ ] 2.1 SQLite schema + migrations (ID-preserving), WAL, pool
- [ ] 2.2 Config (`PAPERLESS_*`), logging, graceful shutdown, CLI (`serve`, `import`, `export`, `reindex`, `user`), pre-migration snapshot
- [ ] 2.3 Auth: users/groups/tokens/sessions/permissions, query-level permission filtering

## 3. API (drive by conformance suite)
- [ ] 3.1 Envelope, pagination, ordering, filter engine, versioning, error shapes
- [ ] 3.2 Entities CRUD (tags, correspondents, types, paths, custom fields, saved views, ui_settings)
- [ ] 3.3 Documents CRUD + files + metadata/notes/history/share/trash
- [ ] 3.4 Bulk edit / bulk download / selection data, incl. PDF ops (merge, split, rotate, delete_pages) via lopdf
- [ ] 3.5 Stub endpoints (mail, workflows, config, remote_version, status, statistics) with schema-valid shapes and write acceptance, covered by conformance suite
- [ ] 3.6 `/api/schema/` serving own OpenAPI doc

## 4. Ingestion
- [ ] 4.1 Job queue + tasks API + crash recovery
- [ ] 4.2 post_document streaming upload, hashing, duplicates
- [ ] 4.3a PDF text-layer extraction, thumbnails, page count
- [ ] 4.3b Neural OCR: rten + ocrs models, orientation/skew, confidence, `Ocr` trait; benchmark corpus (CER, s/page) and language-pack coverage; spike to confirm handwriting/multilingual limits
- [ ] 4.3c Searchable-PDF writer (image + invisible text layer via lopdf); scanned-PDF embedded-image reuse; pdfium fallback for non-image pages
- [ ] 4.4 Consume-dir watcher
- [ ] 4.5 Matching engine incl. pure-Rust auto classifier (TF-IDF + linear/NB, persisted, background retrain)

## 5. Search
- [ ] 5.1 FTS5 schema + query parser (phrases, boolean, fields)
- [ ] 5.2 Highlights, autocomplete, more-like-this

## 6. Frontend
- [ ] 6.1 Shell, router, API client (typed from schema), auth
- [ ] 6.2 Dashboard, list, detail, upload, entities, settings, admin
- [ ] 6.3 a11y, themes, bundle budget

## 7. Migration
- [ ] 7.1 `export` / `import` commands; 7.2 token + password continuity

## 8. Verification
- [ ] 8.1 Conformance suite green; 8.2 real-client smoke tests (Paperless Mobile, Swift Paperless, HA)
- [ ] 8.3 Benchmarks vs. budgets on 100k-doc corpus; 8.4 security review
- [ ] 8.5 `openspec archive bootstrap-whitepaper` once released
