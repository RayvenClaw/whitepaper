<h1 align="center">
  <img src="frontend/public/favicon.svg" width="72" height="72" alt=""><br>
  whitepaper
</h1>

<p align="center">
  Your paper, scanned, read and found again. A self-hosted document archive that takes the place of paperless-ngx,<br>
  as one program without Redis, Celery, Postgres or Python.
</p>

<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="https://github.com/RayvenClaw/whitepaper/wiki">Wiki</a> ·
  <a href="docs/android.md">Android app</a> ·
  <a href="docs/moving-from-paperless-ngx.md">Moving from paperless-ngx</a> ·
  <a href="docs/configuration.md">Configuration</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/documents-dark.webp">
    <img src="docs/screenshots/documents-light.webp" alt="The list of documents with small previews, correspondents, types, coloured tags and dates" width="100%">
  </picture>
</p>

whitepaper is written in Rust, keeps everything in SQLite and in plain files, and reads scans on your own computer. It speaks the REST API of
[paperless-ngx](https://github.com/paperless-ngx/paperless-ngx), so existing mobile apps, scanner scripts and integrations go on working once they have
the new address. It can take over a whole paperless-ngx archive, and write one for the way back.

## What it can do

* **Read**: every image and scanned page is recognised by Tesseract (German and English in the image, [more if you like](docs/configuration.md#text-recognition))
  and becomes a searchable PDF. In a PDF with text and scans only the scans are read. Rotated pages are turned. Fully offline.
* **Cut to fit**: a photo of a letter on a table, black scanner margins or a crooked page are noticed, and a cut that straightens them is proposed. One
  click accepts it; corners can be moved by hand.
* **Clean up**: a photo or a bad scan can be made to look like a printed page: white paper, dark writing, no shadows, and creases smoothed out. Only when you
  ask for it, and no letter is made up or redrawn. The original file is never changed, so cuts and cleaning can be undone.
* **Find**: phrases, `AND/OR/NOT`, `prefix*`, `title:`/`tag:`/`correspondent:`, completion and similar documents. "Rechnung" also finds "Rechnungen", and words
  split at the end of a line are whole. Ctrl+K finds documents, labels, views and pages from anywhere.
* **File**: tags, correspondents, types, storage paths and custom fields, set by rules (`any`, `all`, `literal`, `regex`, `fuzzy`) or learned from what you filed
  before. Filters save as views, an inbox is gone through one by one, and many documents are changed at once.
* **Work on PDFs**: turn, delete pages, split, merge, read again. Scan with the phone's camera, several photos to one PDF.
* **Write**: memos and letters for window envelopes, with address book and templates, become documents. Notes from Markdown, text files or Google Keep can be imported.
* **Keep track**: the dashboard lists what is due next. An emergency folder hands the documents your relatives need out as a ZIP.
* **Share**: users, groups, permissions for each document, and links with an end date.
* **Be safe**: two-factor sign-in, sessions you can end, throttled sign-ins, and [backups](docs/backups.md) that are read back and checked: encrypted archives or a
  Proxmox Backup Server.
* **Arrange it**: colours, light or dark, text size, menu, dashboard, columns of the list. It is kept with the account, so it is the same on every computer.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/document-dark.webp">
    <img src="docs/screenshots/document-light.webp" alt="A document: its page on the left; title, date, correspondent, type, tags and custom fields on the right" width="100%">
  </picture>
</p>

## The Android app

A native app, also in Rust. It keeps your library on the phone, so searching, reading and filing work without a connection. Its scanner finds the edges
of a page, takes the photo by itself and straightens it, and everything the web page can do can be done there, too. App and server speak mutual TLS with
each other without anything to set up.

| | | | |
|---|---|---|---|
| ![The start page: search, inbox, one tap to a scan or a memo, saved views](docs/screenshots/app-home.webp) | ![The list of documents, month by month](docs/screenshots/app-documents.webp) | ![A photographed page with its corners found](docs/screenshots/app-scan.webp) | ![The start page in the dark look](docs/screenshots/app-dark.webp) |

Download `whitepaper-v….apk` from the [latest release](https://github.com/RayvenClaw/whitepaper/releases/latest) on the phone and open it (Android 9 or newer,
64-bit ARM). [More about the app](docs/android.md)

The pictures show the real interface with documents made up for them.

## Get started

You need Docker with Compose on a 64-bit Intel or AMD computer. In a new folder:

```sh
curl -fLo compose.yaml https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/compose.prod.yaml
curl -fLo .env https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/.env.example
mkdir consume && sudo chown 1000 consume    # what is put in here is taken in
```

Set `PAPERLESS_ADMIN_PASSWORD` in `.env`, then start it and open `http://localhost:8000`. The first user is `admin`.

```sh
docker compose up -d
```

To upgrade, run `docker compose pull && docker compose up -d`. The database is copied before it is changed. Put a version such as `v1.2.3` into
`WHITEPAPER_TAG` to decide yourself when that happens.

For access from outside put a reverse proxy with HTTPS in front of it, or a VPN; [phones can do without either](docs/phones.md#phones-without-a-vpn).

There is no ready image for ARM computers such as a Raspberry Pi. Building one from this repository is prepared but not tested, and goes without the client for Proxmox
Backup Server: `docker compose build --build-arg PBS_CLIENT=false && docker compose up -d`.

## Documentation

The [wiki](https://github.com/RayvenClaw/whitepaper/wiki) explains step by step how to use and run whitepaper. The reference is here:

| Page | What it covers |
|---|---|
| [Configuration](docs/configuration.md) | every environment variable and command |
| [Moving from paperless-ngx](docs/moving-from-paperless-ngx.md) | taking over an archive, and going back |
| [The Android app](docs/android.md) | what it does, and its limits |
| [Phones and mutual TLS](docs/phones.md) | how app and server know each other, and a port for phones only |
| [Backups](docs/backups.md) | local archives, Proxmox Backup Server, restoring |
| [API differences](compat-exceptions.md) | where it differs from paperless-ngx on purpose, and how that was compared |
| [Development](docs/development.md) | building, testing, releasing |

## What it does not do

* It fetches no mail and runs no workflows. Those of paperless-ngx are stored for the apps that ask for them, but nothing happens.
* No barcodes, no separator pages, no tags inside tags, and one version of each document.
* No sign-in with OIDC or passkeys.
* No app for iOS. Apps made for paperless-ngx work.

## Responsible AI disclosure

Much of this repository was written with the help of AI coding tools. Most of the critical code, such as sign-in, the encryption, the backups and restoring them, and
anything that changes or deletes documents, was reviewed by hand, to the best of my ability. Not every line was. If something looks wrong, please say so, as described
under [Contributing](#contributing), or privately through [SECURITY.md](SECURITY.md) if it affects security.

## Contributing

Bug reports, ideas and changes are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) says what a change should look like. Please report security problems
privately, as [SECURITY.md](SECURITY.md) describes.

## Licence

Copyright © 2026 RayvenClaw

whitepaper, that is the server, its web UI and the app, is free software: you may use, share and change it under the terms of the
[GNU General Public License, version 3](LICENSE) (GPL-3.0-only). It comes with no warranty.

It is version 3 only, not "or any later version", because the app is made with [Slint](https://slint.dev), which can be had under exactly that version. Works
of others that are part of it are under licences that allow this. The app shows their notices under *About*, the web UI under *Settings → About*, and the
image has them in `/usr/share/doc/whitepaper`. The image also has programs that whitepaper only starts, such as Tesseract and the Proxmox Backup client; their
terms are in `/usr/share/doc/*/copyright`, and where to get their source code is in `/usr/share/doc/whitepaper/sources.txt`.

The skills in `.agents/skills` are from [OpenSpec](https://github.com/Fission-AI/OpenSpec), under the [MIT licence](.agents/skills/LICENSE-OpenSpec).

whitepaper speaks the API of [paperless-ngx](https://github.com/paperless-ngx/paperless-ngx), which is under the GPL, too, but is not part of that project.
