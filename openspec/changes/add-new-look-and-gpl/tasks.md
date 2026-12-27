# Tasks

- [x] 1.1 Shared controls, all pages, landscape; verify: the app's tests, which find every control by its name, at 320 dp, with a large font and on its side
- [x] 1.2 Cards by month; verify: `docs.rs` tests
- [x] 1.3 Pages beside each other; verify: `tests/app.rs`
- [x] 1.4 Undo after moving to the trash; verify: `core/tests/sync.rs`, `tests/touch.rs`
- [x] 1.5 The keyboard goes with the page its field was on; verify: emulator
- [x] 1.6 No sync is lost; verify: `core/tests/sync.rs`, each moment of a sync
- [x] 2.1 Licence texts, manifests, gates; verify: `cargo deny check` in both workspaces
- [x] 2.2 Notices in the app; verify: built APK, read in the emulator
- [ ] 2.3 Notices with the server's image and in the web UI: on the branch `claude/server-and-web`
- [ ] 3.1 On real phones
