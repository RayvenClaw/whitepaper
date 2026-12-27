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
  via `--build-arg OCR_LANGS="deu eng fra"`) and turned into a searchable PDF; the original is kept. In a PDF with text and scans
  only the scans are read. Rotated pages are fixed automatically. Fully offline.
* **Cut to fit**: uploaded pictures and scanned PDF pages that show more than the paper (a photo of a letter on a table, black scanner
  margins) or lie crooked are noticed, and a cut that straightens them is proposed after the upload and on the document's page. One
  click accepts it; corners can be moved by hand, for any scanned page. The original file is never changed, so a cut can be undone.
* **Clean up scans**: a photo or a bad scan can be made to look like a printed page: white paper, no shadows, folds or yellow light, dark and
  sharp writing, in colour, grey or black and white. Only when you ask for it, on the document's page (*File tools → Clean up scan…*, with a
  preview of each) or for many documents at once (*Clean up scans…* in the list). The text is read again from the cleaned page. The original
  file is never changed, so it can be undone.
* **Smooth out creases**: tick it while cleaning up, and paper that was folded or crumpled becomes flat: bent edges and lines straight, the shadows of the
  folds gone. No letter is made up or redrawn, and much more of the text is recognised. The app's scanner can do it, too.
* **Accounts**: HttpOnly cookie sessions with CSRF protection, TOTP two-factor authentication with recovery codes, session management, login throttling, light/dark/system theme.
* **Backup**: consistent database snapshot + media, to local `tar.zst` archives (optionally passphrase-encrypted, verified after writing, retention) and/or to a **Proxmox Backup Server** (certificate fingerprint pinned manually, optional Proxmox client-side encryption with key management). Scheduler, run history and admin page included; restore is an offline `whitepaper restore`.
* **Web UI**: filters (dates, several tags, "without", custom field conditions) that save as views, a review mode for the inbox with suggestions, bulk editing, PDF tools (turn, delete pages, split, merge, read again), scanning with the phone camera (several photos, turned and cropped, become one PDF), custom fields, share links with an end date, per-document permissions, users and groups, system status; works on phones.
* **Yours to arrange**: accent colour, light or dark, text size, spacing, date format; which entries the menu has and in what order, the first page, the parts
  of the dashboard, the columns of the document list (custom fields too) or cards instead, the layout of a document's page. Kept with the account, so it is the same on every computer.
* **Writing**: memos and letters (for window envelopes, with address book and templates) become PDF documents; notes from Markdown, text files or Google Keep can be imported.
* **Deadlines and emergency folder**: the dashboard lists what is due next, by a date field you choose; documents your relatives need are handed out as a ZIP with a page that lists them.
* **At your fingertips**: Ctrl+K finds documents, labels, views and pages from anywhere; shortcuts lead through lists and documents (`?` lists them); everything a filter
  finds can be selected at once, and *Undo* brings back what was deleted. The page can be installed like an app.
* **Search**: SQLite FTS5 — phrases, `AND/OR/NOT`, `prefix*`, `title:`/`tag:`/`correspondent:` fields, autocomplete, more-like-this. "Rechnung" also
  finds "Rechnungen", and words that are split at the end of a line are whole; `"Rechnung"` in quotes finds just that.
* **Matching**: `any/all/literal/regex/fuzzy` plus a pure-Rust `auto` classifier (TF-IDF + naive Bayes).
* **Migration**: import a whole paperless-ngx archive in the web UI or on the command line ([how](#moving-from-paperless-ngx)): files, text, IDs,
  notes, custom fields, saved views, share links, permissions, users and their passwords. `whitepaper export <dir>` writes the same
  format, for `document_importer` of paperless-ngx 3.6 to read: nobody is locked in.

## Android app

[`mobile/`](mobile) is a native app in Rust (no web view). Every release has a signed APK: download `whitepaper-v….apk` from the
release page on the phone and open it (Android 9 or newer, 64-bit ARM). It keeps working without a connection:

* **At a glance**: four tabs. *Home* has a search field, the inbox and the number of documents, one tap to a scan, a memo or anything else new, your
  saved views and document types with counts, and the latest documents as pages; *Documents* the list with search, views, filters and sorting, month by
  month, with small previews, without any, or as large pages beside each other; *Labels* all tags, correspondents and types; *Inbox* what still has
  to be checked, ticked off one by one, with an undo. **+** in the middle of the bar scans or adds files from everywhere, pulling a page down syncs, and holding the app's icon offers scan, add and search.
* **Quick**: lists, labels and search are there at once, also with ten thousand documents and in the middle of a sync. Push a document in the inbox to the
  right when you are done with it, hold one in the list to select several, swipe to get from one document to the next. Enlarged pages are as sharp as the
  screen. A handle at the edge leads anywhere in a long list; a tap on the tab you are on leads back to its top.
* **Library**: details, text, thumbnails and files of your documents are on the phone; search, filters, reading, editing (title,
  date, correspondent, type, tags, notes, trash) and your saved views work offline and are synced later. New tags, correspondents and
  types can be created while there is a connection. Files are downloaded over Wi-Fi unless you allow
  mobile data; keep all of them or only those you open or mark.
* **Uploads**: chosen files, files shared from other apps and scans wait in a queue and are sent as soon as there is a connection,
  also when the app is closed or the phone was restarted. A file is never uploaded twice.
* **Scanning**: point the camera at a page: its edges are marked while you move, and once the app is 90 % sure and the page lies still it takes the photo by
  itself. Lay down the next page and go on; the same one is not taken twice. A button takes photos by hand, *Auto* can be switched off, and there is a light. Pages are
  straightened, shadows removed, creases and folds smoothed out if you like, and all become one PDF; title, date, correspondent, type and tags can be set right there. All on the phone; the server recognises the text after the upload.
* **Writing**: memos and letters, also without a connection; receipts from the QR code on the till (fetched from the shop, or read from an Austrian register code).
* **Your phone**: app lock with finger, face or PIN, no screenshots, documents in the system's file picker, a widget, notifications about new documents and
  deadlines (the phone asks your server itself every few hours; no push service), several servers, own HTTP headers.
* **Your server**: its tasks, its trash and all of its administration, in the app.
* **Backup**: one file with everything on the phone, optionally encrypted, by hand or daily/weekly into a folder. Restore it in the
  app, without any server, or on a new server with `whitepaper import`.
* **Safety**: if the server suddenly lacks most documents (e.g. it was set up anew), the phone keeps its copy and asks.
  On a phone without any free space the documents stay readable. A certificate the phone does not know is used only after you compared its fingerprint.

* **Mutual TLS**: app and server know each other's keys, and only they can read what goes between them, also over plain `http://` or through a
  reverse proxy. There is nothing to set up ([below](#mutual-tls-between-app-and-server)).
* **Without a VPN**: if you like, phones use a port of their own that lets in nobody else ([below](#phones-without-a-vpn)).

* **Everything the web page can do**: labels with their matching rules, custom fields, saved views, share links, permissions; several documents at once;
  turning, deleting, splitting, merging, cutting and cleaning up pages; users and groups, the server's backup, its settings and state, the import from
  paperless-ngx; your password, two-factor code, browsers and phones. These need a connection; editing and labelling do not.

That the app keeps up with the web page is a rule of this project, and `npm test` in `frontend` checks it ([`openspec/project.md`](openspec/project.md)).

Known limits: the app has no screen reader (TalkBack) support, because its UI toolkit has none on Android yet; background work runs
when Android allows it, which some manufacturers delay. Settings that are about the browser's window itself, such as the width of the page, are in the web page only.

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
2. In whitepaper, as administrator: *Upload* → *Import from paperless-ngx*, and choose the ZIP file. It is sent in parts of 16 MB (so proxies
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

`serve` · `--version` (with licence and source) · `phone list|approve <code>|remove <id|all>` · `import <export dir, ZIP file or phone backup>` · `export <dir>` · `reindex` · `user create|passwd|reset-mfa` · `backup run|list|verify|key` · `restore`

## Configuration

`TZ` is the time zone of the backup schedule, for example `Europe/Vienna`; without it that is UTC.

`PAPERLESS_*` environment variables (`WHITEPAPER_*` aliases): `DATA_DIR`, `MEDIA_ROOT`, `CONSUMPTION_DIR`, `PORT`,
`MTLS_PORT`, `MTLS_ADDRESS`, `MTLS_BIND_ADDR`, `ADMIN_USER`, `ADMIN_PASSWORD`, `OCR_MODE` (`skip|redo|force|off`), `OCR_LANGUAGE` (e.g. `deu+eng`), `FILENAME_FORMAT`, `TASK_WORKERS`,
`PDFIUM_LIB`, `BACKUP_DIR`, `BACKUP_PBS_REPOSITORY`, `BACKUP_PBS_FINGERPRINT`, `BACKUP_PBS_PASSWORD[_FILE]`, `BACKUP_PASSPHRASE[_FILE]`, `CONSUMER_RECURSIVE`, `CONSUMER_SUBDIRS_AS_TAGS`, `CONSUMER_IGNORE_PATTERNS`, `EMPTY_TRASH_DELAY`. Invalid values fail startup with a precise message.

Failed sign-ins are logged one per line (`failed login for user "…" from <address>`), for tools such as fail2ban. The address is that of the connection; what `X-Forwarded-For`
says counts only if the connection comes from a private address, as with a reverse proxy beside whitepaper.

Administrators change some of it in the web UI, under **Settings → Server**: when text is read and in which languages, file names, the watched folder, how long
the trash is kept, and the name of the archive. That takes effect at once, without a restart, and goes before the environment variables until it is taken back there.

## Mutual TLS between app and server

When you sign in with the app at the server's ordinary address, both make a connection of their own inside of it, with keys on both sides.
No second port, no certificate, no reverse proxy and no setting is needed, and it works with any of them in place:

```
 phone ══ http:// or https://, a reverse proxy or none ══ whitepaper, port 8000
   └───── TLS 1.3 inside: this phone's key ◄──► this server's key ─────┘
```

* **Nobody in between can read or change anything**: not on the same Wi-Fi with a plain `http://192.168.…` address, and not a reverse proxy or
  whoever took it over. That goes for the password, too: it is sent only inside.
* **A stolen token is worth nothing.** It works only together with the phone's key, which is made inside Android's key store and cannot leave it.
* **The phone never falls back** to an unprotected connection once it signed in this way, and talks to no server with another key.
* With an `https://` address the certificate tells that it is your server. With `http://` nothing does, so the app shows the server's key as a
  code before it sends the password: compare it with *Settings → Security → Phones* on the web page, or with `whitepaper phone list`.

It protects the connection and is no wall around the server: the phone may do what its user may do, and the port still answers browsers. To let phones in
from the internet but nobody else, see the [next section](#phones-without-a-vpn).

A reverse proxy has to pass on the headers for changing the protocol, as for WebSockets. Traefik and Caddy do so by themselves; nginx needs
`proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade";`. If it does not, the app signs in as
before, protected by the proxy's certificate alone, and says so in its settings. Phones that signed in with an older version keep working; sign in
again to protect them. The algorithms are the same as [below](#phones-without-a-vpn).

## Phones without a VPN

This is optional and adds a wall: keep whitepaper itself (web UI, API, share links) inside your VPN and make only a second port public. It
speaks mutual TLS with phones you paired and refuses everyone else before a single byte of HTTP is read. A reverse proxy in front of it is
optional.

| | general port (`PAPERLESS_PORT`, 8000) | phone port (`PAPERLESS_MTLS_PORT`, off by default) |
|---|---|---|
| reachable from | VPN / home network only | the internet, straight or through a reverse proxy |
| lets in | browser sessions, tokens, passwords | paired phones: their key **and** that phone's own token |
| serves | everything | what the app needs; no sign-in, accounts, settings, backups, share links or web pages |

With a reverse proxy, the phone puts one TLS connection inside another and checks them in this order. If one is not right it stops there. Without
one, the first step falls away:

```
 phone ══ 1. TLS: is this the proxy's public certificate, for its name? ══ reverse proxy
   └───── 2. TLS inside it: does the server hold the key I was paired with? ─────────────── whitepaper
          3. only now the phone shows its own key; is it one that was approved? ◄────────── whitepaper
          4. only now the phone sends its token and asks for documents ───────────────────►
```

Only the phone sees the whole chain. The reverse proxy passes on bytes it cannot read, and learns neither the token nor which phone it
is. whitepaper knows nothing of the proxy's certificate. Taking over one of the two is not enough to pass for the other.

**Set up**

1. Set `PAPERLESS_MTLS_PORT=8443` and `PAPERLESS_MTLS_ADDRESS`:
   * without a reverse proxy to `mtls://phone.example.org:8443`, the name (or IP address) and port that lead to this port from outside, for example by
     port forwarding in your router. That is all; go on with step 3.
   * with one to `phone.example.org` (the public name, with `:port` if it is not 443).
2. Let the reverse proxy end TLS for that name with a public certificate and pass on **the plain TCP stream** to the port:
   * Traefik: a *TCP* router with `tls=true`; [`compose.traefik.yaml`](compose.traefik.yaml) has it, with the VPN-only router for the web UI.
   * nginx: `stream { server { listen 443 ssl; ssl_protocols TLSv1.3; ssl_certificate …; proxy_pass whitepaper:8443; } }`; HAProxy: `mode tcp` with `bind … ssl crt …`.

   The proxy must offer TLS 1.3 with X25519MLKEM768 (Traefik 3.4+, or anything with OpenSSL 3.5+). An HTTP proxy (an HTTP router, Cloudflare's
   proxy) cannot pass it on.
3. At home or over the VPN, sign in with the app at the *internal* `https://` address, with password and second factor. The app shows a code.
4. In a terminal on the server: `docker compose exec whitepaper whitepaper phone approve <code>`. Type the number it answers into the app.
   **If the server does not accept the code, do not go on**: something between phone and server exchanged the keys.

From then on the app uses the public name for everything you do every day, and the VPN is no longer needed for that. What the phone port does not
serve (administration, sharing, changing files, your account) works from the phone, too, but only where it reaches the *internal* address: at home or over the VPN.

**How it is protected**

* Inside connection: TLS 1.3 and nothing to negotiate. Key exchange with ML-KEM-1024 *and* P-384 (both would have to be broken), AES-256-GCM,
  and a server key of ML-DSA-87: post-quantum algorithms at the highest security level. What is recorded today cannot be read with a quantum computer later.
* The phone's key is made inside Android's key store (in a separate security chip where there is one) and cannot be exported. Such chips
  only do P-256, which is not post-quantum; the token, more than 150 random bits sent inside, covers for that.
* Each side accepts exactly the other's key. There is no certificate authority for the inner connection that could be stolen or tricked.
* The code compares both keys and the token over a way no proxy can touch, your terminal. Someone who knows the password still cannot pair a phone.
* A stolen token is useless without the phone, on both ports. A phone cannot get a token, change a password or reach administration,
  delete documents for good (only move them to the trash) or give them to someone else.
* Without the right name (SNI) the server does not even show its key. Connections that say nothing do not keep phones out.
* **Settings → Security → Phones** or `whitepaper phone remove <id>` shuts a phone out at once, open connections included. Phones
  not used for 90 days are forgotten.
* The server's key is `phone-port.mldsa87.key` in the data directory, the same one for both ports. It is not in backups: after a restore, sign in
  again with the phones.

What remains: whoever holds an unlocked phone sees what is on it, so use a screen lock and remove lost phones. Whoever takes over the server
itself has the documents. The proxy in front of the *web UI* does see passwords typed there, and yours while pairing. The public port can be flooded like any other.

## Testing

```sh
cargo test                                   # unit + API integration tests (needs tesseract for the OCR tests)
scripts/routes_check.py URL USER PASS         # every paperless-ngx route exists
scripts/e2e_compare.py REF OURS USER PASS FX  # same scenario against real paperless-ngx and whitepaper, diffed
scripts/fixtures.py FX                        # draws the documents the next one uploads
node scripts/e2e_ui.cjs URL USER PASS FX      # browser end-to-end test of the web UI (Playwright)
scripts/fuzz_api.py URL USER PASS                 # every request with one wrong value, 30 000 in all: none may be an error 500 (disposable server, three PDFs)
node scripts/e2e_import_ui.cjs URL USER PASS ZIP   # import page with a real paperless-ngx export (fresh whitepaper)
scripts/e2e_backup.py URL PASS REPO FINGERPRINT PBSPASS   # backups against a real Proxmox Backup Server + local archives + restores
(cd frontend && npm test)                     # the web UI, and that the app can do everything it can (src/parity.test.ts)
WHITEPAPER_E2E_URL=http://… WHITEPAPER_E2E_PASSWORD=… cargo test -p whitepaper-mobile --test e2e   # in mobile/: the app's screens against a real, disposable server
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

## Licence

Copyright © 2026 RayvenClaw

whitepaper, that is the server, its web UI and the app, is free software: you may use, share and change it under the terms of the
[GNU General Public License, version 3](LICENSE) (GPL-3.0-only). It comes with no warranty.

It is version 3 only, not "or any later version", because the app is made with [Slint](https://slint.dev), which can be had under exactly that version. Works
of others that are part of it are under licences that allow this. `cargo deny` checks that for every crate and fails on any other licence (`deny.toml`,
`mobile/deny.toml`), and `npm test` for what is sent to browsers. Their notices are collected by [`mobile/notices.py`](mobile/notices.py) with every build. The app
shows them under *About*, the web UI under *Settings → About*, and the image has them in `/usr/share/doc/whitepaper`.

The image also has programs that whitepaper only starts, such as Tesseract and the Proxmox Backup client. They have terms of their own, in `/usr/share/doc/*/copyright`.

Whoever hands on the app or the image has to offer its source code, too. `SOURCE_URL` tells `mobile/build-apk.sh` and `docker build` (`--build-arg SOURCE_URL=https://…`)
where that is, for the pages *About* and for `whitepaper --version`; the workflows set it to the tag in the repository that runs them.

whitepaper speaks the API of [paperless-ngx](https://github.com/paperless-ngx/paperless-ngx), which is under the GPL, too, but is not part of that project.
