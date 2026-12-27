# Tasks

## 1. Foundation
- [x] 1.1 Toolchain image `docker/mobile.Dockerfile` with pinned SDK, NDK, PDF library; verify: `docker build` succeeds
- [x] 1.2 `mobile/` workspace (`core`, `app`), `deny.toml`, `check.sh` (fmt, deny, clippy, tests); verify: `check.sh` passes in the image

## 2. Library and sync (core)
- [x] 2.1 Local database: documents, entities, full-text search, filters, sorting, edits; verify: unit tests
- [x] 2.2 HTTP client: sign-in incl. second factor, certificate trust and pin; verify: tests against a TLS test server
- [x] 2.3 Pull: listing, text, removal check, mass-removal protection, resumable verified downloads; verify: tests with interruptions
- [x] 2.4 Offline edits: merge, push, refusal, overlay; verify: tests
- [x] 2.5 Upload queue: states, retry, duplicate check, task polling; verify: tests with a lost answer and a crash while sending
- [x] 2.6 End-to-end test against a real whitepaper server; verify: `WHITEPAPER_E2E_URL=… cargo test`

## 3. Scanning and rendering (core)
- [x] 3.1 Edge detection, perspective correction, clean-up filters, orientation; verify: tests on synthetic photos
- [x] 3.2 PDF writer and scan draft that survives a restart; verify: the PDF renders and has the right pages
- [x] 3.3 Page rendering for PDF, image, text; verify: tests

## 4. Device backup
- [x] 4.1 Write, verify, encrypt, restore, queue included; verify: round-trip, wrong-passphrase and damage tests
- [x] 4.2 Server: `whitepaper import <file>`; verify: a phone backup imported into an empty server

## 5. App
- [x] 5.1 Screens: connect, documents, filters, document, viewer, scan, uploads, settings, backup; verify: UI tests with screenshots
- [x] 5.2 Java layer, manifest, icons, `build-apk.sh`; verify: signed APK passes `apksigner verify`
- [x] 5.3 Run in an emulator (Android 13 and 14): sign in, sync, view offline, share into the app offline and deliver with the app closed, scan with the app killed while the camera is open, backup by hand and on schedule; verify: screenshots

## 6. Delivery
- [x] 6.1 `.github/workflows/android.yaml` on `v*` tags: checks, signed APK, release attachment; verify: its scripts run locally against a stand-in for the release API
- [x] 6.2 README: install, features, signing key; verify: the documented commands work as written

## 7. Second round
- [x] 7.1 Single failures do not stop a sync; downloads end cleanly when signing out; verify: tests with a server failing for one document
- [x] 7.2 Saved views offline, one tap to leave the inbox; verify: every supported rule compared with a real server
- [x] 7.3 Libraries of 20 000 documents: list and search below 100 ms on a build machine; verify: `cargo run --release --example big`
- [x] 7.4 Restore on Android without a server, update over an older version, screens with a camera notch; verify: emulator

## 8. Look and navigation
- [x] 8.1 Overview, labels and inbox pages, cards, sheets, Material 3 theme; verify: UI walkthrough incl. 320 dp, emulator
- [x] 8.2 Details for scans, filters by date span and storage path, remembered filters; verify: tests against a real server, UI walkthrough
- [x] 8.3 Upgrade of the database on phones with an earlier version; verify: unit test, update in the emulator
- [x] 8.4 Calendar for dates, new labels from the picker, undo in the inbox; verify: sync test, UI walkthrough
- [x] 8.5 Calmer pages laid out for 420 × 933 dp with camera hole and gesture bar; verify: UI walkthrough at that size, 320 dp, large font, landscape; emulator
- [x] 8.6 Readable with full storage, a page instead of closing when the library cannot be opened; verify: test on a full disk, UI walkthrough, emulator with full storage
- [x] 8.7 Pull to sync, shortcuts on the icon; verify: UI walkthrough, emulator
- [x] 8.8 Server: tokens in use are not pruned; verify: test with 25 sign-ins

## 9. After the first release
- [ ] 9.1 Try the APK on a real phone (arm64, a manufacturer's keyboard and camera); verify: the scenarios of 5.3
