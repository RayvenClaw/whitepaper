**whitepaper** is a self-hosted document archive. It takes in your letters, bills and scans, reads the text in them on your own computer, files them, and finds
them again. It is one program without Redis, Celery, Postgres or Python, and it speaks the API of
[paperless-ngx](https://github.com/paperless-ngx/paperless-ngx), so apps and scripts made for that go on working.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/docs/screenshots/documents-dark.webp">
  <img src="https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/docs/screenshots/documents-light.webp" alt="The list of documents with small previews, correspondents, types, coloured tags and dates">
</picture>

## Where to begin

| You want to… | Read |
|---|---|
| try it, or set it up for good | [Installation](Installation), then [First steps](First-Steps) |
| bring an archive from paperless-ngx | [Moving from paperless-ngx](Moving-from-paperless-ngx) |
| have your documents on your phone | [The Android app](Android-App) |
| reach it from outside your home | [HTTPS and access from outside](HTTPS-and-Access-from-Outside) |
| be sure nothing gets lost | [Backups and restoring](Backups-and-Restoring) |
| use it from a script | [REST API](REST-API) |
| find out why something does not work | [Troubleshooting](Troubleshooting) |

## How a document gets in, and is found again

1. **It arrives**: as an upload, from the watched folder, from the phone's scanner, or over the API. → [Adding documents](Adding-Documents)
2. **It is read**: pages without text go through text recognition and become a searchable PDF. The original file is kept.
3. **It is filed**: rules, and what whitepaper learned from your archive, set tags, correspondent and type. → [Labels and automatic filing](Labels-and-Automatic-Filing)
4. **You check it**: new documents wait in the inbox until you are done with them. → [Inbox and deadlines](Inbox-and-Deadlines)
5. **You find it**: by a word, a label, a date, or a saved view. → [Finding documents](Finding-Documents)

## What it does not do

* It fetches no mail and runs no workflows.
* It knows no barcodes, no separator pages, no tags inside tags, and one version of each document.
* There is no sign-in with OIDC or passkeys, and no app for iOS. Apps made for paperless-ngx work.

## This wiki and the repository

The wiki explains how to use and run whitepaper. The full reference for a version is in the repository beside its code: [`docs/`](https://github.com/RayvenClaw/whitepaper/blob/main/docs) and the
[changelog](https://github.com/RayvenClaw/whitepaper/blob/main/CHANGELOG.md). Where the two differ, the repository is right.
