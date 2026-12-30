# Proposal

## Why

With few examples 1.4.0 leaves most types open (with 100 news articles filed it finds the type of 15 %), and then offers nothing on the page of the document either. A word that is part of a longer one, or
that the text recognition misread, counts for nothing. And a letter from a doctor often gets the birthday of the patient as its date.

## What Changes

- **Types, tags and storage paths** are learned from pieces of words beside whole words, with one method instead of two.
- **Not sure of the type**: the page of the document suggests up to three, the most likely first.
- **Birthdays** are recognised in more layouts, and by what other documents say, and are not taken for the date of a document. *Fill in what is missing* corrects those that were.
- **The benchmark** has two more collections: scanned papers of ten types, and receipts whose shop is not named in the text.

## Capabilities

### Modified Capabilities
- `ingestion`

## Impact

- No migration; it learns anew within a minute after the update. No new fields in the API: the suggested types come where they always did.
- Learning takes more processor time: about 2 seconds instead of 0.3 with 2000 documents.
