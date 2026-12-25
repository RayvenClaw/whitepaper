# Proposal

## Why

The app read and wrote its library on the thread that draws. With 10,000 documents and 200 correspondents a tap on a label took 2.7 s and a search 3.4 s, and while a sync wrote,
every tap waited for it, 2 s in the measurement. Nothing in the app moved: sheets and pages were there or gone from one picture to the next. The first quick flick at the top of
a list did nothing, or opened the document it began on, because the gesture for pulling the page down held back every press for a tenth of a second. A document showed "Loading…"
before its first page, and was blurred when looked at closely.

## What Changes

- Everything that reads or writes is done beside the screen, which shows what it was given last. Lists come from an index that has all they need.
- Pages, sheets, questions and messages come and go visibly. With "Remove animations" in the phone's settings nothing moves.
- Pages one comes back to are where they were left, also the four main ones, the settings and a document.
- A document shows the picture of its first page at once. Enlarged pages are drawn anew where one looks, as sharp as the screen.
- Fingers do more: push a document in the inbox aside when done with it, hold one in the list to select it, swipe from one document to the next, pull a sheet down, scroll long
  lists by a handle, tap the chosen tab to get to its top. None of it holds back scrolling.
- The app asks for as many pictures a second as the screen can show.
- What was begun on one page does not lead to another page any more if the user has gone elsewhere meanwhile.

## Not taken over

- The web page stays as it is: these are the ways of a phone. It loses nothing, and the app lacks nothing it has.
- Rubber-band and glow at the ends of lists: the toolkit has them for iOS only.

## Capabilities

### Modified Capabilities
- `mobile/app-shell`: a screen that never waits, motion, gestures, places kept.
- `mobile/offline-library`: how documents are shown.

## Impact

- `mobile/core`: schema 5 of the phone's library (made when it is opened first, 0.1 s for 10,000 documents); `names.rs`, shared with the server, has a key to sort by.
- `mobile/app`: `ctl/library.rs` is new, `docs.rs` and `viewer.rs` are new inside, and every sheet and list in `ui/`.
- No new dependencies.
