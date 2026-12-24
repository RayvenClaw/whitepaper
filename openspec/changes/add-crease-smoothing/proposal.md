# Proposal

## Why

Cleaning up a scan evened out broad shadows only. Paper that was folded or crumpled still looked it: dark panels between folds became black
bars or brown stains, every crease left its shadow in colour and grey, and the lines of writing stayed bent, which also made the text
recognition miss many words.

## What Changes

- Cleaning up a page can also smooth out its creases and folds: the bent edges of the paper and its bent lines become straight, and the light
  and shadow of the folds go. Works with each look (colour, grey, black and white).
- It is a choice of its own, off unless somebody ticks it, with a preview; for all pages or one, and for several documents at once.
- The app has the same: on a document's *Clean up scan* page, for several documents, and in its own scanner, where the choice is remembered for
  the next pages and can be set in the settings.
- As before, nothing is done or proposed by itself, and the original file stays, so it can be undone.

## Not taken over

- Neural networks for this (DocTr, DocRes and others): a hundred megabytes and more for the server and the phone, and they paint
  the page anew, so they can change letters and figures. Here places are moved and made brighter or darker, nothing else.
- Filling in what a fold hides, and removing stains and holes: that would be made up.

## Capabilities

### Modified Capabilities
- `ingestion`: pages without their creases.
- `web-ui`: choosing it.
- `mobile/management`, `mobile/scanning`: the same in the app.

## Impact

- `mobile/core/src/creases.rs`, one source for server and app, like `names.rs` and `compose.rs`. No new dependencies.
- One column more in the server's and in the app's database; `smooth` in `POST /api/documents/{id}/looks/`, in the `bulk_edit` method `clean_up`,
  in the pictures for the preview, and in export and import. Without it everything is as it was.
- Cleaning up such a page takes about 2 seconds more.
