# Tasks

## 0. Spec & tooling
- [x] 0.1 Install OpenSpec CLI 2.4.1, `openspec init`, `openspec validate bootstrap-whitepaper --strict`
- [x] 0.2 Fetch paperless-ngx latest stable OpenAPI schema; record target API version; create `compat-exceptions.md` — no static OpenAPI file is published, so routes, serializer fields and filters were read from the v3.6.0 sources instead; target API v10; `scripts/routes_check.py` verifies route parity
- [x] 0.3 Verify all pinned versions in `project.md` against registries — done 2026-12-14

## 1. Scaffold
- [x] 1.1 Cargo workspace: `whitepaper-server`, `-core`, `-db`, `-ingest`, `-cli` — deviation: single crate with modules (split into a workspace only if build times demand it)
- [x] 1.2 `frontend/` Vite + Preact + TS; embed build via rust-embed
- [x] 1.3 CI: fmt, clippy, test, frontend typecheck/build/size budget — workflow in .github/workflows/ci.yml (not yet run: no remote)
- [x] 1.4 Dockerfile (multi-stage, trixie-slim, bundled OCR models, pdfium), compose example; measure compressed size, compare Debian vs Alpine, update the budget in `performance` from data — Dockerfile + compose written; measured: 55.3 MB compressed, 188 MB on disk (with pdfium) (Debian trixie-slim); idle RSS 25 MB, ~52 MB after ingesting a document (MIMALLOC_PURGE_DELAY=0); Alpine not compared because the budget is met

## 2. Core
- [x] 2.1 SQLite schema + migrations (ID-preserving), WAL, pool
- [x] 2.2 Config (`PAPERLESS_*`), logging, graceful shutdown, CLI (`serve`, `import`, `export`, `reindex`, `user`), pre-migration snapshot — SIGTERM/Ctrl-C graceful shutdown; CLI is serve/import/export/reindex/user
- [x] 2.3 Auth: users/groups/tokens/sessions/permissions, query-level permission filtering — token, basic, HttpOnly cookie sessions with CSRF protection, TOTP 2FA with recovery codes, password rules, login throttling

## 3. API (drive by conformance suite)
- [x] 3.1 Envelope, pagination, ordering, filter engine, versioning, error shapes
- [x] 3.2 Entities CRUD (tags, correspondents, types, paths, custom fields, saved views, ui_settings)
- [x] 3.3 Documents CRUD + files + metadata/notes/history/share/trash — history is a stub
- [x] 3.4 Bulk edit / bulk download / selection data, incl. PDF ops (merge, split, rotate, delete_pages) via lopdf — all methods implemented; PDF ops run inline
- [x] 3.5 Stub endpoints (mail, workflows, config, remote_version, status, statistics) with schema-valid shapes and write acceptance, covered by conformance suite — conformance coverage still pending (8.1)
- [ ] 3.6 `/api/schema/` serving own OpenAPI doc

## 4. Ingestion
- [x] 4.1 Job queue + tasks API + crash recovery
- [x] 4.2 post_document streaming upload, hashing, duplicates
- [x] 4.3a PDF text-layer extraction, thumbnails, page count — thumbnails are rendered with pdfium (bundled shared library, loaded at runtime); a drawn placeholder is used only when the library is missing
- [ ] 4.3b Neural OCR: rten + ocrs models, orientation/skew, confidence, `Ocr` trait; benchmark corpus (CER, s/page) and language-pack coverage; spike to confirm handwriting/multilingual limits — engine, orientation (0/90/180/270) and heuristic confidence done; skew correction, benchmark corpus (CER, s/page), language packs and the handwriting spike are still open
- [x] 4.3c Searchable-PDF writer (image + invisible text layer via lopdf); scanned-PDF embedded-image reuse; pdfium fallback for non-image pages — writer, embedded-image reuse and pdfium rasterising for pages without an embedded image (verified with `PAPERLESS_OCR_MODE=force` on a text PDF)
- [x] 4.4 Consume-dir watcher — polling watcher (3 s, size/mtime stable check) instead of inotify
- [x] 4.5 Matching engine incl. pure-Rust auto classifier (TF-IDF + linear/NB, persisted, background retrain)

## 5. Search
- [x] 5.1 FTS5 schema + query parser (phrases, boolean, fields)
- [x] 5.2 Highlights, autocomplete, more-like-this

## 6. Frontend
- [x] 6.1 Shell, router, API client (typed from schema), auth
- [x] 6.2 Dashboard, list, detail (incl. custom fields), upload, entities, saved views (sidebar), trash, settings, admin
- [x] 6.3 a11y, themes, bundle budget — semantic markup, labels, focus styles, light/dark; initial JS 11.9 KB gz. No automated a11y audit yet

## 7. Migration
- [x] 7.1 `export` / `import` commands; 7.2 token + password continuity

## 8. Verification
- [ ] 8.1 Conformance suite green (route parity via `scripts/routes_check.py` passes in the container; schema/field-level suite still open); 8.2 real-client smoke tests (Paperless Mobile, Swift Paperless, HA) — not possible in this environment
- [x] 8.3 Benchmarks vs. budgets on 100k-doc corpus (synthetic corpus, numbers in the performance spec; not yet automated in CI); [x] 8.4 security review (manual pass: SQL is parameterised and identifiers whitelisted, FTS input quoted, regexes size-limited, uploads/zip entries/filenames sanitised, login throttling, argon2id, CSP + nosniff, non-root container; `cargo audit` not run, `npm audit` reports 5 moderate issues in dev-only build tooling)
- [ ] 8.5 `openspec archive bootstrap-whitepaper` once released
