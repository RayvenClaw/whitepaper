# Configuration

whitepaper is configured with environment variables. They have the names paperless-ngx uses, so an existing `.env` mostly fits.
[`compose.prod.yaml`](../compose.prod.yaml) passes the common ones on from [`.env`](../.env.example). An invalid value stops the start with a
message that names it.

Every `PAPERLESS_…` variable can also be written `WHITEPAPER_…`, except for `PAPERLESS_PDFIUM_LIB` and those of backups.

## In the web UI

Administrators change some of it under **Settings → Server**: when text is read and in which languages, file names, the watched folder, how long
the trash is kept, and the name of the archive. That takes effect at once, without a restart, and goes before the environment variables until it is
taken back there.

## Variables

The defaults are those of the image.

### Server

| Variable | Default | What it is |
|---|---|---|
| `PAPERLESS_ADMIN_USER` | `admin` | name of the first account; only used on the first start |
| `PAPERLESS_ADMIN_PASSWORD` | made up, and written to the log | its password, at least 8 characters; only used on the first start |
| `PAPERLESS_PORT` | `8000` | port of the web UI and the API |
| `PAPERLESS_BIND_ADDR` | `0.0.0.0` | address it listens on |
| `PAPERLESS_MTLS_PORT` | off | a second port for [paired phones only](phones.md#phones-without-a-vpn), e.g. `8443` |
| `PAPERLESS_MTLS_ADDRESS` | | where phones reach that port: `host[:port]` behind a reverse proxy, `mtls://host:port` without one |
| `PAPERLESS_MTLS_BIND_ADDR` | as `PAPERLESS_BIND_ADDR` | address that port listens on |
| `PAPERLESS_TASK_WORKERS` | `1` | documents that are read at the same time |
| `PAPERLESS_THREADS_PER_WORKER` | one for each core, up to 4 | pages of a document that are read at the same time; fewer if little memory is free, as each needs up to 150 MB |
| `PAPERLESS_EMPTY_TRASH_DELAY` | `30` | days until what is in the trash is deleted for good, at least 1 |
| `PAPERLESS_COMPAT_VERSION` | `3.6.0` | version of paperless-ngx that apps are told |
| `TZ` | UTC | time zone of the backup schedule, e.g. `Europe/Vienna` |
| `RUST_LOG` | `info` | how much is logged |

### Text recognition

| Variable | Default | What it is |
|---|---|---|
| `PAPERLESS_OCR_LANGUAGE` | `deu+eng` | languages, as Tesseract calls them. Others have to be in the image: `docker build --build-arg OCR_LANGS="deu eng fra" .` |
| `PAPERLESS_OCR_MODE` | `skip` | `skip`: only pages without text; `redo`: read again what was recognised before; `force`: every page; `off`: none |

### Files

| Variable | Default | What it is |
|---|---|---|
| `PAPERLESS_DATA_DIR` | `/usr/src/paperless/data` | database, keys, search index |
| `PAPERLESS_MEDIA_ROOT` | `/usr/src/paperless/media` | the documents |
| `PAPERLESS_CONSUMPTION_DIR` | `/usr/src/paperless/consume` | watched folder: what is put there is taken in and removed. Has to be writable by uid 1000 |
| `PAPERLESS_CONSUMER_RECURSIVE` | `false` | also look into its subfolders |
| `PAPERLESS_CONSUMER_SUBDIRS_AS_TAGS` | `false` | the names of the subfolders become tags |
| `PAPERLESS_CONSUMER_IGNORE_PATTERNS` | files of macOS, Windows, Synology, Syncthing | what is left lying there, separated by commas |
| `PAPERLESS_FILENAME_FORMAT` | | template for the names of stored files, e.g. `{{ created_year }}/{{ correspondent }}/{{ title }}` |
| `PAPERLESS_PDFIUM_LIB` | set in the image | folder with `libpdfium.so`, only for running it without the image |

### Backups

What is saved on the page **Backup** goes before these. Each secret can also come from a file: add `_FILE` to the name of its variable.

| Variable | Default | What it is |
|---|---|---|
| `PAPERLESS_BACKUP_DIR` | `<data>/backups` | folder for local archives |
| `PAPERLESS_BACKUP_PASSPHRASE` | | encrypts them |
| `PAPERLESS_BACKUP_PBS_REPOSITORY` | | Proxmox Backup Server: `user@realm[!token]@host[:port]:datastore` |
| `PAPERLESS_BACKUP_PBS_FINGERPRINT` | | fingerprint of its certificate |
| `PAPERLESS_BACKUP_PBS_PASSWORD` | | password or secret of the API token |
| `PAPERLESS_BACKUP_PBS_ENCRYPT` | `false` | encrypt before sending |
| `PAPERLESS_BACKUP_PBS_KEY_PASSWORD` | | password of the encryption key, if it has one |

More in [Backups](backups.md).

## Failed sign-ins

They are logged one per line (`failed login for user "…" from <address>`), for tools such as fail2ban. The address is that of the connection; what
`X-Forwarded-For` says counts only if the connection comes from a private address, as with a reverse proxy beside whitepaper.

## Command line

In the container: `docker compose exec whitepaper whitepaper <command>`. `--help` explains each.

| Command | What it does |
|---|---|
| `serve` | runs the server; the default |
| `import <export dir, ZIP file or phone backup>` | [takes over an archive](moving-from-paperless-ngx.md) |
| `export <dir>` | writes everything in the format of paperless-ngx |
| `backup run`, `list`, `verify`, `key` | [backups](backups.md) |
| `restore` | restores one into an empty directory, while the server is off |
| `reindex` | builds the search index anew |
| `evaluate` | measures how well documents are filed by themselves, with those of your archive; changes nothing |
| `user create`, `passwd`, `reset-mfa` | accounts, also when nobody can sign in any more |
| `phone list`, `approve <code>`, `remove <id\|all>` | [phones](phones.md) |
| `--version` | version, licence and where the source code is |
