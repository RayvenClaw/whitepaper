# Proposal

## Why

What `improve-automatic-filing` promised was measured with made-up documents. With real ones it is different: in a small archive the new way finds the type of far fewer documents than 1.3.1
did (27 % instead of 69 %), and the date of 41 % of scanned receipts is not read. Whoever runs whitepaper cannot tell either how well it does with their documents.

## What Changes

- **A benchmark** with real, public documents, which anybody can run against any version.
- **`whitepaper evaluate`** measures with the documents of an archive, and changes nothing.
- **Types and storage paths**: if no single word gives it away, all words count together. How sure it has to be weighs a wrong label against a missing one.
- **Tags**: the same for where to stop, with fewer words.
- **Dates**: with dashes, two-digit years, names of months between dashes, and month first where it cannot be the day.
- **Less work**: the preview of a text file is packed without loss, which takes a fraction of the time.

## Capabilities

### Modified Capabilities
- `ingestion`

## Impact

- No migration; it learns anew within a minute after the update. No change to the API, the web UI or the app.
