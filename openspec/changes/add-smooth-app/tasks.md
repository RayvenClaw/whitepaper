# Tasks

- [x] 1.1 An index for lists, labels counted in one go; verify: `mobile/core/src/store.rs` tests, `examples/big.rs`
- [x] 1.2 Reading and writing beside the screen; verify: `a_sync_that_writes_does_not_stop_the_screen`, which fails with the old code
- [x] 1.3 Rows drawn when they come into view, pictures of those on the screen first; verify: the app's tests as they were, `measure` in `tests/smooth.rs`
- [x] 2.1 Sheets, pages, questions and messages come and go; verify: pictures of their way (`film`), the app's tests with every page
- [x] 2.2 Pages are where they were left; verify: `tests/touch.rs`
- [x] 2.3 Late answers lead nowhere, taps count while something is read; verify: `tests/manage.rs` and `tests/touch.rs`, which fail without it; all tests of the app with `LATE=300`
- [x] 3.1 Gestures that do not hold back scrolling; verify: `tests/touch.rs`, with quick flicks, crooked thumbs and second fingers
- [x] 3.2 A tremble under the finger, and the screen's full rate; verify: built
- [x] 4.1 A document's cover at once, sharp parts; verify: `core/src/render.rs`, `tests/touch.rs`
- [x] 5.1 In the emulator with Android 14, 3,000 documents; verify: every gesture, pictures counted for each movement, with and without animations, light and dark
- [ ] 5.2 On real phones
