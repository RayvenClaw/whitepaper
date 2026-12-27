A native app that keeps your library on the phone: searching, reading and filing work without a connection.

| | | | |
|---|---|---|---|
| ![The start page: search, inbox, one tap to a scan or a memo, saved views](https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/docs/screenshots/app-home.webp) | ![The list of documents, month by month](https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/docs/screenshots/app-documents.webp) | ![A photographed page with its corners found](https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/docs/screenshots/app-scan.webp) | ![The start page in the dark look](https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/docs/screenshots/app-dark.webp) |

## Install it

You need Android 9 or newer on a 64-bit ARM phone.

1. On the phone, download `whitepaper-v….apk` from the [latest release](https://github.com/RayvenClaw/whitepaper/releases/latest) and open it. Android asks whether your browser may install apps.
2. Enter the address of your server as you use it in the browser, with `http://` or `https://`, and sign in.
3. With `http://` the app shows the server's key as a code. Compare it with *Settings → Security → Phones* in the web UI.

App and server then speak mutual TLS with each other, also over plain `http://`: nobody in between can read or change anything. There is nothing to set up.

## What it does

* **Library**: details, text and thumbnails are on the phone. Files are downloaded over Wi-Fi unless you allow mobile data, all of them or only those you open or mark. What you change offline is synced later.
* **Scanner**: point the camera at a page. Once its edges are sure and the page lies still, the app takes the photo by itself, straightens it and removes the shadows. Lay down the next page and go on. All pages become one PDF.
* **Uploads**: scans, files, and what other apps share wait in a queue until there is a connection, also after a restart of the phone.
* **Memos, letters and receipts**, the last from the QR code on the till.
* **App lock** with finger, face or PIN; no screenshots; a widget; notifications about new documents and deadlines.
* **Several servers**.
* **Everything the web UI can do**: labels and rules, page tools, users, backups, server settings. These need a connection.

## Useful gestures

| | |
|---|---|
| **+** in the middle of the bar | scan or add, from everywhere |
| pull a page down | sync |
| push a document in the inbox to the right | done with it |
| hold a document in the list | select several |
| swipe on a document | next or previous one |
| hold the app's icon | scan, add, search |

## A backup of the phone

The app can write one file with everything on it, encrypted if you like, by hand or daily/weekly into a folder. It can be restored in the app without any server, or on a new server with `whitepaper import <file>`.
This does not replace the [backup of the server](Backups-and-Restoring).

## Limits

* No screen reader (TalkBack) support: the UI toolkit has none on Android yet.
* Background work runs when Android allows it. Some manufacturers delay it; taking the app out of battery saving helps.
* There is no app for iOS. Apps made for paperless-ngx work.

## From outside your home

Over a VPN the app works as at home. Without one, see [Phones without a VPN](Phones-without-a-VPN). All details: [docs/android.md](https://github.com/RayvenClaw/whitepaper/blob/main/docs/android.md).
