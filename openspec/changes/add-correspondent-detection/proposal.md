# Proposal

## Why

The date of a new document is found by itself, its correspondent hardly ever was. Three things stood in the way:

- A correspondent made in the web UI, the app or by another client had a rule without words, which finds nothing. Nothing said so.
- *Auto* did not know the names of the correspondents. A letter with the name on it was only recognised after others from the same sender had been filed.
- *Auto* always chose the most similar correspondent, even for a sender it had never seen. In a test with made-up letters, all 200 from strangers were given to somebody. It also
  looked only at the 4000 most common words, while an address, a tax number or a customer number is a rare one.

## What Changes

- **By name**: a correspondent whose name is in the text is found, also right after it was made.
- **By what its letters have in common**: from two filed documents on, the words that only one correspondent's letters have tell who sent a new one, also if its name is not in them.
- **Not at any price**: if nobody fits well enough the document gets no correspondent.
- **Without setting it up**: a correspondent without a rule is found by itself. *None* switches that off, and rules still go first.
- **Web UI and mobile app**: new correspondents start with *Auto*, and those without a rule are shown that way.

## Capabilities

### Modified Capabilities
- `ingestion`

## Impact

- No migration: nothing stored about correspondents changes. The model is trained again once after the update.
- Tags, document types and storage paths work as before.
- Correspondents are not made by themselves for senders that are not in the archive yet.
