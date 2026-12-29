# Proposal

## Why

Filing is the work that is left once a document is in the archive, and *Auto* took little of it off people. In a test with 300 made-up documents it found the type of 30 % and
gave wrong ones to a further 3 %; with 6000 documents a fifth of the tags' guesses were wrong. It also learned everything anew every five minutes while somebody worked, also when only a
title had changed. What was in the archive before a rule or label existed had to be filed by hand, and so had a sender that came for the first time.

## What Changes

- **Better**: tags, types and storage paths are learned label by label, from the words that tell them and from who a document is from. Each is tried out on documents held back.
- **Types without a rule** are found by themselves, like correspondents. Tags and storage paths without one are suggested.
- **Dates**: what is written in front of a date counts. A birthday, an order or a period is not the date of a document.
- **New senders**: the company in the text is suggested as a correspondent, made with one click.
- **Older documents**: *Fill in what is missing* does for selected documents what is done for new ones, and leaves what was chosen.
- **Less work for the server**: it learns only when there is something to learn, and at most a fiftieth of the time; rules are made ready once, and fuzzy ones are found much faster.
- **Mobile app**: the same, in the same change.

## Capabilities

### Modified Capabilities
- `ingestion`

## Impact

- No migration. The stored model is replaced when the new one is learned, within a minute after the update.
- API: one more key in the suggestions of a document, one more method of `bulk_edit` (`compat-exceptions.md`).
