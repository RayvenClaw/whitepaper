# Proposal

## Why

Many documents in an archive are photos and look like it: grey paper, shadows, yellow light, pale writing. The app evens out what it scans itself, but
nothing could be done about files that came another way or are in the archive already.

## What Changes

- On request the server cleans up scanned pages: evenly lit white paper, dark and sharp writing; in colour, grey, or black and white.
- On a document's page with a preview of each, for all pages or one; for several documents from the list.
- It is never done or proposed by itself. The original file stays, so it can be undone.
- Pages in black and white are stored like a fax (CCITT G4): sharp, and without loss.

## Not taken over

- Cleaning up every upload automatically: it is the user's choice.
- Neural networks for denoising: they would make the image much larger, and can change letters.

## Capabilities

### Modified Capabilities
- `ingestion`: looks of pages.
- `web-ui`: choosing them.

## Impact

- `src/clean.rs` (pictures), `src/looks.rs` (storage, API), one migration, `fax` as a direct dependency (the TIFF decoder uses it already).
- Scans that came as fax-encoded PDFs are now read in their own resolution instead of being drawn at 2480 pixels first.
