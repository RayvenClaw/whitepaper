# whitepaper

A lean, drop-in replacement for [paperless-ngx](https://github.com/paperless-ngx/paperless-ngx): one Rust binary,
an embedded Preact web UI, SQLite, and **local OCR** — no Redis, Celery, Postgres or Python.
It speaks the paperless-ngx REST API, so existing mobile apps, scanner scripts and integrations keep working.

```sh
docker compose up -d                          # http://localhost:8000, user admin
docker compose logs whitepaper | grep password   # the password made up on the first start (or set PAPERLESS_ADMIN_PASSWORD before)
```

* **API**: `/api/...` is paperless-ngx compatible (token / basic auth, pagination envelope, filters, API versions 1–9,
  `post_document`, bulk edit, share links, trash, tasks, custom fields, permissions). Deviations: [compat-exceptions.md](compat-exceptions.md).
* **OCR**: every image and scanned PDF page is recognised by Tesseract (LSTM engine, German + English in the image, more languages
  via `--build-arg OCR_LANGS="deu eng fra"`) and turned into a searchable PDF; the original is kept. Rotated pages are fixed
  automatically. Fully offline.
* **Cut to fit**: uploaded pictures and scanned PDF pages that show more than the paper (a photo of a letter on a table, black scanner
  margins) or lie crooked are noticed, and a cut that straightens them is proposed after the upload and on the document's page. One
  click accepts it; corners can be moved by hand, for any scanned page. The original file is never changed, so a cut can be undone.
* **Accounts**: HttpOnly cookie sessions with CSRF protection, TOTP two-factor authentication with recovery codes, session management, login throttling, light/dark/system theme.
* **Backup**: consistent database snapshot + media, to local `tar.zst` archives (optionally passphrase-encrypted, verified after writing, retention) and/or to a **Proxmox Backup Server** (certificate fingerprint pinned manually, optional Proxmox client-side encryption with key management). Scheduler, run history and admin page included; restore is an offline `whitepaper restore`.
* **Web UI**: filters (dates, several tags, "without", custom field conditions) that save as views, a review mode for the inbox with suggestions, bulk editing, PDF tools (turn, delete pages, split, merge, read again), scanning with the phone camera (several photos, turned and cropped, become one PDF), custom fields, share links with an end date, per-document permissions, users and groups, system status; works on phones.
* **Writing**: memos and letters (for window envelopes, with address book and templates) become PDF documents; notes from Markdown, text files or Google Keep can be imported.
* **Deadlines and emergency folder**: the dashboard lists what is due next, by a date field you choose; documents your relatives need are handed out as a ZIP with a page that lists them.
* **Search**: SQLite FTS5 — phrases, `AND/OR/NOT`, `prefix*`, `title:`/`tag:`/`correspondent:` fields, autocomplete, more-like-this.
* **Matching**: `any/all/literal/regex/fuzzy` plus a pure-Rust `auto` classifier (TF-IDF + naive Bayes).
* **Migration**: import a whole paperless-ngx archive in the web UI or on the command line ([how](#moving-from-paperless-ngx)): files, text, IDs,
  notes, custom fields, saved views, share links, permissions, users and their passwords. `whitepaper export <dir>` writes the same format.

## Android app

[`mobile/`](mobile) is a native app in Rust (no web view). Every release has a signed APK: download `whitepaper-v….apk` from the
release page on the phone and open it (Android 9 or newer, 64-bit ARM). It keeps working without a connection:

* **At a glance**: four tabs. *Home* has the number of documents, the inbox, your saved views and document types with counts;
  *Documents* the list with search, views, filters and sorting; *Labels* all tags, correspondents and types; *Inbox* what still has
  to be checked, ticked off one by one, with an undo. **+** scans or adds files from everywhere, pulling a page down syncs, and holding the app's icon offers scan, add and search.

* **Library**: details, text, thumbnails and files of your documents are on the phone; search, filters, reading, editing (title,
  date, correspondent, type, tags, notes, trash) and your saved views work offline and are synced later. New tags, correspondents and
  types can be created while there is a connection. Files are downloaded over Wi-Fi unless you allow
  mobile data; keep all of them or only those you open or mark.
* **Uploads**: chosen files, files shared from other apps and scans wait in a queue and are sent as soon as there is a connection,
  also when the app is closed or the phone was restarted. A file is never uploaded twice.
* **Scanning**: photograph the pages; the sheet is found and straightened, shadows are removed, and all pages become one PDF; title,
  date, correspondent, type and tags can be set right there. All on the phone; the server recognises the text after the upload.
* **Writing**: memos and letters, also without a connection; receipts from the QR code on the till (fetched from the shop, or read from an Austrian register code).
* **Your phone**: app lock with finger, face or PIN, no screenshots, documents in the system's file picker, a widget, notifications about new documents and
  deadlines (the phone asks your server itself every few hours; no push service), several servers, own HTTP headers.
* **Your server**: its tasks and its trash, in the app.
* **Backup**: one file with everything on the phone, optionally encrypted, by hand or daily/weekly into a folder. Restore it in the
  app, without any server, or on a new server with `whitepaper import`.
* **Safety**: if the server suddenly lacks most documents (e.g. it was set up anew), the phone keeps its copy and asks.
  On a phone without any free space the documents stay readable. A certificate the phone does not know is used only after you compared its fingerprint.

* **Without a VPN**: paired with the server, the phone connects through a port of its own that lets in nobody else ([below](#phones-without-a-vpn)).

Known limits: the app has no screen reader (TalkBack) support, because its UI toolkit has none on Android yet; background work runs
when Android allows it, which some manufacturers delay; custom field editing, PDF tools and administration are in the web UI, as are saved views with custom field conditions or search operators.

**Releasing.** The `android` workflow builds the APK for every `v*` tag. It needs the signing key once:
`sh mobile/new-signing-key.sh ~/whitepaper-key` makes it and prints the two repository secrets to set
(`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`). Keep the key: Android installs updates only if they are signed with the same one.

**Developing.** Everything runs in the image of `docker/mobile.Dockerfile`:

```sh
docker build -f docker/mobile.Dockerfile -t whitepaper-mobile-dev .
run="docker run --rm -v $PWD/mobile:/src -v wp-mobile-cargo:/cargo -v wp-mobile-target:/target --user 0:0 whitepaper-mobile-dev"
$run sh check.sh                                  # format, licences, clippy, tests including the screens
$run env SCREENSHOTS=/src/target/shots cargo test -p whitepaper-mobile   # pictures of every screen
$run env VERSION=v0.0.1 sh build-apk.sh /src/app-unsigned.apk            # ABI=x86_64 for an emulator; then sign-apk.sh
```

## Moving from paperless-ngx

1. Where paperless-ngx runs: `docker compose exec webserver document_exporter ../export --zip`
2. In whitepaper, as administrator: *Upload* → *Import everything at once*, and choose the ZIP file. It is sent in parts of 16 MB (so proxies
   with a size limit are fine) and goes on after a lost connection. You see what it contains, then start the import.

Or without the browser, e.g. for a very large archive. It takes the ZIP file or the export directory:

```sh
docker compose run --rm -v /path/to/export:/export:ro whitepaper import /export
```

An import only adds. What is here already stays as it is and is not doubled: accounts, groups and custom fields with the same name, labels with the
same name and owner, documents with the same content. So you can import again later to fetch what is new. IDs are kept unless they are taken, so an
import into an empty archive keeps all of them. If anything fails, nothing is changed. Files are compared with their checksums first; missing or
damaged ones stop the import unless you allow it (`--force`). An uploaded export needs free space for the ZIP file (data volume) and
its files (media volume). Mail rules and workflows are not imported, and nested tags become separate ones. Apps sign in again with the same username and password.

## CLI

`serve` · `phone list|remove <id|all>` · `import <export dir, ZIP file or phone backup>` · `export <dir>` · `reindex` · `user create|passwd|reset-mfa` · `backup run|list|verify|key` · `restore`

## Configuration

`PAPERLESS_*` environment variables (`WHITEPAPER_*` aliases): `DATA_DIR`, `MEDIA_ROOT`, `CONSUMPTION_DIR`, `PORT`,
`MTLS_PORT`, `MTLS_ADDRESS`, `MTLS_BIND_ADDR`, `ADMIN_USER`, `ADMIN_PASSWORD`, `OCR_MODE` (`skip|redo|force|off`), `OCR_LANGUAGE` (e.g. `deu+eng`), `FILENAME_FORMAT`, `TASK_WORKERS`,
`PDFIUM_LIB`, `BACKUP_DIR`, `BACKUP_PBS_REPOSITORY`, `BACKUP_PBS_FINGERPRINT`, `BACKUP_PBS_PASSWORD[_FILE]`, `BACKUP_PASSPHRASE[_FILE]`, `CONSUMER_RECURSIVE`, `CONSUMER_SUBDIRS_AS_TAGS`, `CONSUMER_IGNORE_PATTERNS`, `EMPTY_TRASH_DELAY`. Invalid values fail startup with a precise message.

## Phones without a VPN

Keep whitepaper itself (web UI, API, share links) inside your VPN and make only a second port public, which speaks mutual TLS with
phones you paired and refuses everyone else before a single byte of HTTP is read.

| | general port (`PAPERLESS_PORT`, 8000) | phone port (`PAPERLESS_MTLS_PORT`, off by default) |
|---|---|---|
| reachable from | VPN / home network only | the internet |
| lets in | browser sessions, tokens, passwords | paired phones: their key **and** that phone's own token |
| serves | everything | what the app needs; no sign-in, accounts, settings, backups, share links or web pages |

**Set up**

1. Set `PAPERLESS_MTLS_PORT=8443` and `PAPERLESS_MTLS_ADDRESS=phone.example.org` (the public name, with `:port` if it is not 443).
2. Forward that name to the port **without ending TLS**. With Traefik that is a TCP router with `tls.passthrough=true`;
   [`compose.traefik.yaml`](compose.traefik.yaml) has it, together with the VPN-only router for the web UI. A proxy that ends TLS
   (an ordinary HTTP router, Cloudflare's proxy) cannot work, by design.
3. At home or over the VPN, sign in with the app at the *internal* `https://` address, once, with password and second factor. From then
   on the app uses the public name only, and the VPN is no longer needed. A phone that was signed in before has to sign out and in again.

**How it is protected**

* The phone makes its key inside Android's key store (in a separate security chip where there is one). It cannot be exported. The server
  keeps the public half, the phone keeps the fingerprint of the server's key; each accepts exactly the other. There is no certificate
  authority that could be stolen or tricked.
* TLS 1.3 with a post-quantum hybrid key exchange (X25519MLKEM768) and nothing else, no session resumption. Without the right name
  (SNI) the server does not even show its key.
* A stolen token is useless without the phone, on both ports. A phone cannot get a token, change a password or reach administration.
* **Settings → Security → Paired phones** or `whitepaper phone remove <id>` shuts a phone out at once, open connections included. Phones
  not used for 90 days are forgotten.
* The server's key is `phone-port.key` in the data directory. It is not in backups: after a restore, pair the phones again.

What remains: whoever holds an unlocked phone sees what is on it, so use a screen lock and remove lost phones; the public port can be
flooded like any other. Turn on two-factor authentication, as it also guards pairing.

## Testing

```sh
cargo test                                   # unit + API integration tests (needs tesseract for the OCR tests)
scripts/routes_check.py URL USER PASS         # every paperless-ngx route exists
scripts/e2e_compare.py REF OURS USER PASS FX  # same scenario against real paperless-ngx and whitepaper, diffed
node scripts/e2e_ui.cjs URL USER PASS FX      # browser end-to-end test of the web UI (Playwright)
node scripts/e2e_import_ui.cjs URL USER PASS ZIP   # import page with a real paperless-ngx export (fresh whitepaper)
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
