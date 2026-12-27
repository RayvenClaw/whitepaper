# Proposal

## Why

The app worked well but looked like any other: a bar at the edge, grey cards on white, outlined fields, and everything one does with a document at the top of the
screen, where no thumb gets to. The page one starts on was a list of lists.

The project is to be published under the GPL, version 3. The app used Slint under its royalty-free licence, which is no licence of a free work, there was no licence text
anywhere, and the app did not show the notices that nearly every licence in it asks for.

## What Changes

- New arrangement of all pages of the app. Icons, palette, accent colours, type, motion and gestures stay.
- Documents can be seen as large pages beside each other, and lie together by month, or by whatever they are sorted by.
- What was moved to the trash can be taken back from the message that says so.
- A sync that is asked for while a backup or a background job holds the library is no longer lost, nor stopped by that job without need.
- Everything is under GPL-3.0-only, Slint too. The gates let in only licences that go with it.
- The app shows its licence, the notices of all works in it, and where its source code is.

## Not taken over

- "Or any later version": Slint is offered under version 3 only, so the app as a whole could not be passed on under a later one.
- The web UI keeps its look.

## Capabilities

### Modified Capabilities
- `mobile/app-shell`: navigation, start page, ways to see the list, landscape.
- `mobile/offline-library`: no sync is lost.
- `deployment`: licence and notices.

## Impact

- `mobile/app/ui`: every page. `docs.rs` tells a row where its card begins and ends. No new dependencies.
- `mobile/core`: `Store::undelete`, `Engine::undelete`, `Engine::exclusive`.
- `LICENSE`, `mobile/LICENSE`, both `deny.toml`, the manifests; `mobile/notices.py`, `mobile/build-apk.sh`, `docker/mobile.Dockerfile`, the `android` workflow.
