# Proposal

## Why

PaperNext, an app for paperless-ngx, does several things around the archive that whitepaper lacked: writing memos and letters,
receipts by QR code, deadlines, an app lock, several servers, an emergency folder. This change brings those that make sense.

## What Changes

- Memos and letters (DIN 5008 form B, address book, templates) become PDF documents, in the app without a connection and in the web UI.
  One source file lays them out for both (`mobile/core/src/compose.rs`, compiled into the server as well).
- Notes from Markdown, text files and Google Keep are imported as memos.
- App: receipts from a QR code, details before filing, default labels, scan quality, the server's tasks and trash, own HTTP headers,
  several servers, notifications for new documents and deadlines, app lock, no screenshots, file picker, home screen widget,
  sync settings and log, export as ZIP, freeing space, list and start page settings.
- Web UI: labels for uploads and scans, deadlines, dashboard and list settings, emergency folder.

## Not taken over

- Push through a vendor's service: the phone looks at its own server instead. Hints that advertise it.
- "Accept self-signed certificates" as a switch: the app asks to compare the fingerprint, which is safer.
- Other app icons, a second onboarding, translations: no use for documents, or a change of their own.
- Client certificates: a change of its own.

## Capabilities

### New Capabilities
- `writing`: memos and letters.
- `emergency-folder`: documents for relatives.
- `mobile/app-features`: what the app gained.

### Modified Capabilities
- `web-ui`: labels when uploading, deadlines, list and dashboard settings.

## Impact

- Server: `POST /api/compose/{memo,letter,lost}/`, additions to the paperless-ngx API; nothing is stored by them.
- Web settings are kept under the key `whitepaper` of the account's UI settings.
- App: new permissions for notifications and biometrics; new dependency `rqrr` (QR codes).
