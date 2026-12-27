There are two places, and the first goes before the second:

1. **Settings → Server** in the web UI, for administrators. It takes effect at once.
2. **Environment variables** in `.env`. They have the names paperless-ngx uses. After a change run `docker compose up -d`.

An invalid value stops the start with a message that names it: `docker compose logs whitepaper`.

## What people change most

| You want to… | In the web UI | Variable |
|---|---|---|
| change the languages that are read | yes | `PAPERLESS_OCR_LANGUAGE`, e.g. `deu+eng` |
| read also files that have text already | yes | `PAPERLESS_OCR_MODE`: `skip`, `redo`, `force`, `off` |
| name the stored files yourself | [yes](File-Names-and-Folders) | `PAPERLESS_FILENAME_FORMAT` |
| take in subfolders of the watched folder | yes | `PAPERLESS_CONSUMER_RECURSIVE` |
| keep the trash longer or shorter | yes | `PAPERLESS_EMPTY_TRASH_DELAY` (days, 30) |
| give the archive a name | yes | |
| read several documents at the same time | | `PAPERLESS_TASK_WORKERS` (1) |
| set the time zone of the backup schedule | | `TZ` |
| use another port | | `WHITEPAPER_HTTP_PORT` |
| set up backups | [yes](Backups-and-Restoring) | `PAPERLESS_BACKUP_…` |

**All variables with their defaults** are in [docs/configuration.md](https://github.com/RayvenClaw/whitepaper/blob/main/docs/configuration.md).

> [!NOTE]
> `compose.prod.yaml` passes on only the common variables. One it does not have, such as `RUST_LOG` or `PAPERLESS_COMPAT_VERSION`, has to be added under `environment:` as well.

## Other languages

The image reads German and English. For others, build one with their [Tesseract codes](https://tesseract-ocr.github.io/tessdoc/Data-Files-in-different-versions.html), e.g. French:

```sh
git clone https://github.com/RayvenClaw/whitepaper.git && cd whitepaper
docker build --build-arg OCR_LANGS="deu eng fra" -t whitepaper:local .
```

Set `image: whitepaper:local` in your `compose.yaml`, run `docker compose up -d`, and choose the language under *Settings → Server*. Each one more makes reading slower.
Documents that are here already are read again only if you [ask for it](Working-on-Pages#read-the-text-again).
