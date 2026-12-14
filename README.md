# whitepaper

A lean, drop-in replacement for [paperless-ngx](https://github.com/paperless-ngx/paperless-ngx): one Rust binary,
an embedded Preact web UI, SQLite, and **local OCR** — no Redis, Celery, Postgres or Python.
It speaks the paperless-ngx REST API, so existing mobile apps, scanner scripts and integrations keep working.

```sh
docker compose up -d        # http://localhost:8000  (admin / the password from compose.yaml)
```

* **API**: `/api/...` is paperless-ngx compatible (token / basic auth, pagination envelope, filters, API versions 1–9,
  `post_document`, bulk edit, share links, trash, tasks, custom fields, permissions). Deviations: [compat-exceptions.md](compat-exceptions.md).
* **OCR**: every image and scanned PDF page is recognised by Tesseract (LSTM engine, German + English in the image, more languages
  via `--build-arg OCR_LANGS="deu eng fra"`) and turned into a searchable PDF; the original is kept. Rotated pages are fixed
  automatically. Fully offline.
* **Accounts**: HttpOnly cookie sessions with CSRF protection, TOTP two-factor authentication with recovery codes, session management, login throttling, light/dark/system theme.
* **Search**: SQLite FTS5 — phrases, `AND/OR/NOT`, `prefix*`, `title:`/`tag:`/`correspondent:` fields, autocomplete, more-like-this.
* **Matching**: `any/all/literal/regex/fuzzy` plus a pure-Rust `auto` classifier (TF-IDF + naive Bayes).
* **Migration**: `whitepaper import <paperless-ngx export dir>` keeps IDs, notes, custom fields, saved views, share links,
  users, password hashes and API tokens (apps stay logged in). `whitepaper export <dir>` writes the same format.

## CLI

`serve` · `import <dir>` · `export <dir>` · `reindex` · `user create|passwd|reset-mfa`

## Configuration

`PAPERLESS_*` environment variables (`WHITEPAPER_*` aliases): `DATA_DIR`, `MEDIA_ROOT`, `CONSUMPTION_DIR`, `PORT`,
`ADMIN_USER`, `ADMIN_PASSWORD`, `OCR_MODE` (`skip|redo|force|off`), `OCR_LANGUAGE` (e.g. `deu+eng`), `FILENAME_FORMAT`, `TASK_WORKERS`,
`PDFIUM_LIB`, `CONSUMER_RECURSIVE`, `CONSUMER_SUBDIRS_AS_TAGS`, `CONSUMER_IGNORE_PATTERNS`, `EMPTY_TRASH_DELAY`. Invalid values fail startup with a precise message.

## Testing

```sh
cargo test                                   # unit + API integration tests (needs tesseract for the OCR tests)
scripts/routes_check.py URL USER PASS         # every paperless-ngx route exists
scripts/e2e_compare.py REF OURS USER PASS FX  # same scenario against real paperless-ngx and whitepaper, diffed
node scripts/e2e_ui.cjs URL USER PASS FX      # browser end-to-end test of the web UI (Playwright)
```

## Development

```sh
cd frontend && npm ci && npm run build   # the SPA is embedded at compile time
cd .. && cargo test && cargo run -- serve
```

Specs live in [`openspec/`](openspec) (`openspec list`, `openspec validate bootstrap-whitepaper --strict`).
