# Proposal

## Why

The sheet in a photo was found by its outline. A panel of a folded letter has an outline just as good, so of 140 photos of folded, bent and crumpled
sheets the app cut 23 to a part of the sheet, some to half of it or less. When a scan is saved its photos are deleted, so what was cut off was lost. White paper on a
white table was not found at all, and pictures that were a whole page already were sometimes cut to a box printed on them.

## What Changes

- The sheet is told from what it lies on by colour: the rim of a photo mostly shows the table. Folded sheets are found whole, and white paper on a nearly
  white table is found.
- The camera's live picture is looked at in colour, not only by its brightness, and finds the same as the photo.
- The app takes the photo by itself in more cases, and not where things lie on the sheet: there the corners are only proposed.
- Pages that fill the picture are left whole far more often, in the app and on the server.
- App and server use the same source (`scene.rs`). The search by outlines goes from both.
- The image is built with all of `mobile/core/src`: the list of shared files in the `Dockerfile` lacked one, and v0.9.0 could not be built.

## Not taken over

- A neural network for this: 5 to 80 MB for the app, and training data nobody here can check.

## Capabilities

### Modified Capabilities
- `mobile/scanning`: finding the sheet, when the photo is taken.
- `ingestion`: which part of a picture is proposed.

## Impact

- `mobile/core/src/scene.rs` is new; about 900 lines of the old search are gone. No new dependencies.
- `Bridge.look` gets the camera's colours, too.
