# Design

## Context

See proposal.md for the motivation. What shapes the approach:

- The server already speaks everything the app needs: tokens with a second factor (`POST /api/token/` with `code`), document lists
  with `fields=`, `Range` + `ETag` downloads (the ETag is the file's SHA-256), a `checksum__iexact` filter, consumption tasks.
- The same calls exist in paperless-ngx, so the app stays usable with it; ETags there are not SHA-256 and are then only compared.
- CI is Gitea Actions without third-party actions and without bind mounts: sources reach containers through stdin.
- Project rules: latest stable dependencies, few of them, `clippy -D warnings`, licences checked by cargo-deny.

## Goals / Non-Goals

**Goals:** one code base in Rust that can be tested on a build machine including its screens; no data loss in any interruption.

**Non-Goals:** iOS. Text recognition on the phone. Play Store.

Administration, PDF page tools, managing saved views, custom field editing and share links were left to the web UI here at first.
`add-app-parity` brought them to the app and made that a rule of the project.

## Decisions

### Rust all the way, UI in Slint
`mobile/core` (library, sync, queue, scan, backup; no UI, no Android) and `mobile/app` (Slint screens, Android glue).
*Alternatives:* Tauri/WebView reuses the Preact code, but is a web page in an app, has no PDF viewer on Android and ties behaviour
to the phone's WebView version. Kotlin + Rust via UniFFI is the best-integrated look, but half the app would not be Rust.
egui has no usable Android text input. Slint renders natively, supports pinch, insets and IME, and runs headless in tests.
Licence: Slint's royalty-free licence allows this use and asks for the "Made with Slint" badge, shown under Settings → About.

### Look and navigation
Material 3: tonal surfaces, outlined fields, pill buttons, sheets from below, derived from whitepaper's own teal. The structure
(Home, Documents, Labels and Inbox as tabs, large previews on cards, a chip row for view, filters and order, a filter sheet with
Clear and Done, one page for a scan and its details) follows what PaperNext, another client for paperless-ngx, has made
familiar. Its name, colours, icons and texts are not used.

Laid out for tall phones around 420 × 933 dp with a camera hole and a gesture bar (such as the Nothing Phone (3)); the UI test
runs at that size with those insets, and checks 320 dp width, a large system font and landscape as well. To keep it calm: one
margin everywhere, filled shapes instead of outlines and shadows, facts as text rather than badges, one action per row, and
nothing shown that is empty or cannot be used.

### A thin Java layer, no Gradle
Android starts components by Java class name, so four small framework-only classes are unavoidable: `MainActivity` (extends
`NativeActivity`: activity results, share intents, connectivity), `SyncJob` (`JobService`), `Files` (`ContentProvider` for camera
output, viewing and sharing) and `Bridge` (static helpers called from Rust). No AndroidX, so no Gradle and no Maven:
`mobile/build-apk.sh` runs cargo, javac, d8, aapt2, zipalign, apksigner. *Alternative:* Gradle/AGP adds a second dependency tree
and hundreds of MB to CI for four files.

### Own Cargo workspace
`mobile/Cargo.lock` is separate: the server image, its cache and its licence gate do not change. `mobile/deny.toml` additionally
allows the Slint licence and MPL-2.0-style terms only where a dependency needs them.

### SQLite is the source of truth on the phone
The UI only reads the local database; the network only writes to it. Being offline is then not a special mode. One database file
(WAL), FTS5 for search. Files live beside it as `files/<id>/{view,original}` and `thumbs/<id>`; a row is written after the file was
fsynced and renamed, so a crash leaves at worst an unreferenced file, which is swept at start.

### Sync: compare a slim listing
Order: edits → uploads → running tasks → library → files. The library step lists all documents with
`fields=` everything except `content`, 1000 per page, ordered by id. *Alternative:* `modified` as a cursor misses permission changes,
removals and notes (adding a note does not touch `modified`). Text is fetched only for documents whose `modified` changed.
Paging is not a snapshot: a removal between pages shifts the rest by one, so a document can be missed. Therefore documents missing
from the listing are asked for by `id__in` before they are removed, and mass removals wait for the user.
Pending edits are applied again on top of what the server sent, so they never flicker back.

### Uploads: checksum before resend
States: `waiting → sending → processing(task) → done | failed`. `sending` is committed before the first byte leaves. Any attempt
after the first asks for a document with the same SHA-256 and for a task with the same file name younger than the first attempt.
The local file is deleted only when the document exists. 4xx answers fail permanently except 401 (sign in again), 408 and 429.

### "As soon as there is a connection"
In the foreground a network callback starts a sync. Otherwise `JobScheduler`: a persisted one-shot job with a network constraint
exists whenever uploads or edits wait, and a periodic job (6 h) refreshes the library. A process-wide lock keeps to one sync at a
time; Android stopping a job sets a cancel flag that is checked between chunks. *Alternative:* a permanent foreground service would
be faster by seconds and cost battery and a permanent notification.

### Certificates
rustls with the phone's own store read from its files (`/apex/com.android.conscrypt/cacerts`, `/system/etc/security/cacerts`,
user-added authorities), so home CAs work; otherwise a pinned SHA-256 of the server certificate, as with the backup server in the
web UI. Signatures are always verified, only the chain and name check is replaced by the pin.

### Scanning
Photos are taken by the phone's camera app writing into a file we name (`ACTION_IMAGE_CAPTURE`): no camera permission, the best
picture the phone can take, works offline. Edge detection on a 500-px copy: grey → blur → Canny and a brightness threshold → contours
→ largest convex quadrilateral; validated by area and angles, otherwise the full photo. Corners are always adjustable. The
PDF writer matches the web UI's (one JPEG per page, fitted to A4). *Alternative:* ML Kit's scanner needs Google Play services.

### Backup format
`tar.zst`, or `tar.zst.age` with a passphrase, the server's own building blocks. Inside: a paperless-ngx export (`manifest.json` + files)
so the server can import it, plus `phone.json` (checksums, format version, queue). Written straight to the chosen place, then read back
and verified. "Offline backup" was read as this plus the complete copy on the phone itself.

### Signing and version
`versionName` is the tag, `versionCode` is `major*1000000 + minor*1000 + patch`. The key comes from the repository secrets
`ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD`. Android installs an update only over the same key, so building with a
throwaway key when they are missing would create releases that cannot be updated: the job fails at once instead.
Application id `at.linuxio.whitepaper`, minSdk 28 (Android 9), arm64-v8a.

### Testing without a phone
`core` runs against a scripted HTTP server for every interruption and, opt-in, against a real whitepaper server. Screens run in
Slint's software renderer: tests find elements by accessible label, press them with touch events, check that nothing leaves a 320 dp
screen, and store screenshots. The APK itself is checked in an emulator by hand; the CI runner has no KVM.

### What the emulator taught (Android 13 and 14)
- Skia comes compiled with a recent NDK: with an older one the APK builds but does not start. NDK r30, and the linker refuses
  unresolved symbols.
- Android recreates the activity for changes an app cannot opt out of (theme overlays). `android_main` then runs again in the same
  process, so window state ends with the window (`ctl::closed`) and events in between are kept.
- A keyboard's unfinished word can land in the next field when the focus moves (Slint 1.19). Names and codes are entered without
  suggestions, and a word arriving in one piece right after the change is taken back.

## Risks / Trade-offs

- [Slint has no accessibility support on Android yet: no screen reader] → labels and roles are set, so it works once Slint has it.

- [The phone's JobScheduler may delay background work, some vendors heavily] → the foreground path does not depend on it; the queue
  shows what waits.
- [`JobScheduler`'s network constraint wants a validated internet connection; a LAN without internet may not start jobs] → opening the app syncs.
- [The local library is protected by Android's app sandbox and device encryption, not by a separate key] → `allowBackup=false`,
  sign-out erases it.
- [The APK is about 35 MB, mostly Slint's renderer and the PDF library, stored uncompressed so that Android loads them in place] → only arm64 is shipped.
- [Whole library on the phone can be large] → free-space floor, Wi-Fi by default, "opened and marked only" setting.
