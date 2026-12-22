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
* **Backup**: consistent database snapshot + media, to local `tar.zst` archives (optionally passphrase-encrypted, verified after writing, retention) and/or to a **Proxmox Backup Server** (certificate fingerprint pinned manually, optional Proxmox client-side encryption with key management). Scheduler, run history and admin page included; restore is an offline `whitepaper restore`.
* **Web UI**: filters (dates, several tags, "without", custom field conditions) that save as views, a review mode for the inbox with suggestions, bulk editing, PDF tools (turn, delete pages, split, merge, read again), scanning with the phone camera (several photos, turned and cropped, become one PDF), custom fields, share links with an end date, per-document permissions, users and groups, system status; works on phones.
* **Search**: SQLite FTS5 — phrases, `AND/OR/NOT`, `prefix*`, `title:`/`tag:`/`correspondent:` fields, autocomplete, more-like-this.
* **Matching**: `any/all/literal/regex/fuzzy` plus a pure-Rust `auto` classifier (TF-IDF + naive Bayes).
* **Migration**: `whitepaper import <paperless-ngx export dir>` keeps IDs, notes, custom fields, saved views, share links,
  users, password hashes and API tokens (apps stay logged in). `whitepaper export <dir>` writes the same format.

## CLI

`serve` · `import <dir>` · `export <dir>` · `reindex` · `user create|passwd|reset-mfa` · `backup run|list|verify|key` · `restore`

## Configuration

`PAPERLESS_*` environment variables (`WHITEPAPER_*` aliases): `DATA_DIR`, `MEDIA_ROOT`, `CONSUMPTION_DIR`, `PORT`,
`ADMIN_USER`, `ADMIN_PASSWORD`, `OCR_MODE` (`skip|redo|force|off`), `OCR_LANGUAGE` (e.g. `deu+eng`), `FILENAME_FORMAT`, `TASK_WORKERS`,
`PDFIUM_LIB`, `BACKUP_DIR`, `BACKUP_PBS_REPOSITORY`, `BACKUP_PBS_FINGERPRINT`, `BACKUP_PBS_PASSWORD[_FILE]`, `BACKUP_PASSPHRASE[_FILE]`, `CONSUMER_RECURSIVE`, `CONSUMER_SUBDIRS_AS_TAGS`, `CONSUMER_IGNORE_PATTERNS`, `EMPTY_TRASH_DELAY`. Invalid values fail startup with a precise message.

## Testing

```sh
cargo test                                   # unit + API integration tests (needs tesseract for the OCR tests)
scripts/routes_check.py URL USER PASS         # every paperless-ngx route exists
scripts/e2e_compare.py REF OURS USER PASS FX  # same scenario against real paperless-ngx and whitepaper, diffed
node scripts/e2e_ui.cjs URL USER PASS FX      # browser end-to-end test of the web UI (Playwright)
scripts/e2e_backup.py URL PASS REPO FINGERPRINT PBSPASS   # backups against a real Proxmox Backup Server + local archives + restores
```

## Development

```sh
cd frontend && npm ci && npm run build   # the SPA is embedded at compile time
cd .. && cargo test && cargo run -- serve
```

Specs live in [`openspec/`](openspec) (`openspec list`, `openspec validate bootstrap-whitepaper --strict`).

## Backups

Enable them under **Backup** (administrators) or with environment variables. A backup is a consistent database snapshot plus the
document files.

* **Local**: `tar.zst` archives in `PAPERLESS_BACKUP_DIR` (default `<data>/backups`; mount a separate volume for it). Set a
  passphrase and archives are encrypted (age). Each archive is read back and verified before the run counts as successful.
* **Proxmox Backup Server**: set repository (`user@realm[!token]@host[:port]:datastore`), the server's **certificate fingerprint**
  (copied by you from the PBS dashboard; whitepaper never trusts a certificate automatically), and the password or API-token secret
  (`PAPERLESS_BACKUP_PBS_PASSWORD` or `…_FILE`, or the settings page). Enable *client-side encryption* to create a Proxmox key
  (shown once; **keep a copy**, without it encrypted snapshots cannot be restored) or import an existing one. The PBS user needs the
  `DatastoreBackup` role (plus `Datastore.Prune` if whitepaper should prune).
* **Restore** (offline, into an empty directory):

```sh
whitepaper restore --from whitepaper-backup-….tar.zst[.age] --to /restore
PAPERLESS_BACKUP_PBS_PASSWORD=… whitepaper restore --pbs-snapshot host/whitepaper/2026-12-14T02:30:00Z \
  --repository user@pbs@host:datastore --fingerprint aa:bb:… [--keyfile key.json] --to /restore
PAPERLESS_DATA_DIR=/restore/data PAPERLESS_MEDIA_ROOT=/restore/media whitepaper serve
```
