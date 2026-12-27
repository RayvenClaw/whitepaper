# Design

## What stays and what changes

The icons, the palette with its nine accent colours, the type, the motion and what fingers can do are what makes the app whitepaper, and stay. What changes is where things are and what
they stand on:

- Cards are light and lie on a darker ground, not the other way round. What a card is about stands above it.
- The bar with the main pages floats, with **+** in its middle: a scan is what most people open the app for.
- What can be done with a document is in a bar below it. The number of the page floats over the page.
- Questions, the calendar and sheets come from below, to where the thumb is.
- Fields are filled and keep their name inside. A list to choose from says what it is for also once something is chosen.
- On its side, a phone has the bar at the left: there it is height that is short.

## Cards by month

A row knows from the model whether it is the first or the last of its card, and the word above it (`DocModel::place`). It depends on the rows beside it, so whenever a row comes,
goes or changes, those next to it are told as well. The words are those of the handle beside the list. Orders without anything in common, such as the serial number, have one card.

## Pages beside each other

The rows of this list are numbers, and each takes its documents from the same model as the other list, so ticking, syncing and searching work as there. Pictures are twice as wide
then; fewer of them are kept, so that they take half as much memory again as the small ones at most.

## Undo, and syncs that got lost

A deletion still waiting in the queue is taken out of it. Otherwise the server is asked for the documents, once what is being sent has arrived. An empty list is never sent: servers took
it for the whole trash. If one of several is not in the trash the server refuses all, so they are asked for one by one then.

Trying this in the emulator brought an old fault to light: now and then the phone did not get the document back until the next sync. Every background job took the library for itself
to look whether a backup was due, and a sync asked for in that moment was forgotten. Now `exclusive` is entered only for a backup that is due, and `sync` waits for it.

## Numbers in bubbles

Their width comes from the number of digits, not from the measured text: with the renderer phones use, Slint 1.19 keeps the old width if the text changes on a page that is not shown.
The renderer of the tests does not do that; the emulator showed it.

## Licence

GPL-3.0-only. Checked: all crates of both workspaces, the npm packages, Skia and what is compiled into it, PDFium and what is compiled into it. Worth knowing:

- Slint: GPL-3.0-only is one of its three licences. The badge its royalty-free one asks for is gone; the list of notices names it.
- AWS-LC: what it has from OpenSSL is under Apache-2.0 today. OpenSSL's old licence would not go with the GPL.
- FreeType (in Skia and PDFium): its own licence goes with version 3 of the GPL, not with version 2.
- `webpki-root-certs` (CDLA-Permissive-2.0) is in the lock file for other systems only and never built; the gate looks at the systems that are.
- Android's own libraries are part of the system the app runs on, which the GPL exempts.

`notices.py` goes through the crates that end up in the program, takes the licence texts from their sources, and fails if a crate has none that can be shown.
*Alternative:* `cargo-about`: one more tool to build, and it does not know Skia and PDFium.

## Limits

- Tried in the emulator with Android 14, not on a real phone.
- The page view starts at the top when one changes to it.
