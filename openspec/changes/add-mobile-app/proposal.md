# Proposal

## Why

The web UI works on a phone only while the server is reachable. Paper turns up, and documents are needed, exactly where there
is no connection: at a counter, on a train, in a cellar. An Android app that keeps its own copy of the archive and its own queue
makes whitepaper usable there, and gives the archive a second, independent copy.

## What Changes

- A native Android app in Rust (`mobile/`): Rust core, Rust UI, no WebView.
- The library (metadata, text, thumbnails, files) is kept on the phone: listed, searched, filtered, read and edited offline.
- Uploads (files, shared files, scans) go into a durable queue and are sent as soon as there is a connection, also when the app
  is closed or the phone was restarted.
- Paper is scanned with the phone camera: page edges found, perspective corrected, cleaned up, saved as one PDF. All on the phone.
- The phone's copy can be written to a backup file (optionally encrypted), by hand or on a schedule, without a server; the
  backup can be restored in the app or imported into a whitepaper server.
- `whitepaper import` also accepts such a backup file, not only an unpacked directory.
- Every `v*` tag builds, tests and signs the APK and attaches it to the Gitea release of that tag.

## Capabilities

### New Capabilities
- `mobile/app-shell`: connecting to a server, certificate trust, settings, sign-out, coexistence with Android (back, dark mode, sharing).
- `mobile/offline-library`: the on-device copy of the archive: sync, offline viewing, search, offline edits.
- `mobile/upload-queue`: the durable upload queue and its delivery guarantees.
- `mobile/scanning`: turning photographed paper into a PDF on the device.
- `mobile/device-backup`: backup files written by the phone and restoring them.

### Modified Capabilities
None are archived yet; the deltas below add requirements to capabilities introduced by `bootstrap-whitepaper`.
- `deployment`: adds the APK build on version tags.
- `migration`: adds importing a phone backup file.

## Impact

- New: `mobile/` (own Cargo workspace, so the server's lock file, image and licence gate are unaffected),
  `docker/mobile.Dockerfile`, `.gitea/workflows/android.yaml`.
- Server: `src/migrate.rs`, `src/main.rs` (import of an archive file). No API change; the app uses the existing paperless-ngx API.
- New dependency family with its own licence terms: Slint (royalty-free licence, needs an attribution in the app).
- The repository needs signing secrets before the first tag, see design.md.
