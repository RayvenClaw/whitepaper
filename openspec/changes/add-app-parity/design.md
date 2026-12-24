# Design

## Context

See proposal.md for the motivation. The app is Slint and Rust with a library of its own; the web UI is Preact. They share no screens. About thirty pages were
missing, most of them forms and lists over the API.

## Decisions

### One page, described in Rust
`ui/panel.slint` draws a page of cells (field, switch, choice, button, picture, …); a `Board` in `ctl/panel.rs` says what it asks the server, which cells it
has and what a tap does. *Alternative:* a Slint component per page, as the first pages have; with thirty more, each feature would cost four places instead of one,
and that is how a rule like this one gets broken. *Alternative:* showing the web page in the app: needs a WebView, and a way for its session to use the phone's key.

### The check compares sources
`frontend/src/parity.test.ts` reads the requests out of both sources, and the pages, settings, columns, filters and bulk actions out of the web UI's own tables.
It runs with the web UI's tests, because that is where the gap is made. What it cannot find by itself, `mobile/parity.json` names, with a text that must stand in the
app's sources, so that the entry cannot outlive the feature. Comments and tests do not count. *Alternative:* a list in the documentation: nobody is stopped by it.
It proves that the app has the feature, not that it works: that is what `mobile/app/tests/manage.rs` (every page used, requests compared) and
`mobile/app/tests/e2e.rs` (the same screens against a real server) are for.

### Changes to labels go the way they always went
Setting tags, correspondents, fields and the like, also for many documents, are edits in the phone's queue: they work without a connection and through the port for paired phones.
What changes files or accounts needs the server at once.

### Paired phones: the ordinary address, not a wider port
The port for paired phones faces the internet and serves the library only, so that a stolen phone can do little from elsewhere. The rule does not weaken that. The server
accepts an approved phone's key and token on its ordinary address, too, which such setups keep inside the network; the app asks there
(`Engine::home`), says so when it is out of reach, and never falls back to the public port. *Alternative:* serving administration on the port, perhaps as an option: it would
be the first thing to look for on a stolen phone.

### What only the server can find
A saved view with a condition the phone cannot apply is asked for with each sync, and the numbers of its documents are kept. A search with operators is asked for while typing; without
a connection its words have to do.

## Risks / Trade-offs

- [The check reads sources with patterns; an address put together in an unusual way escapes it] → it fails if it finds suspiciously few, and unknown methods count as found
  only for the same address.
- [Text in `parity.json` can be satisfied without a working feature] → tests that use every page.
- [More pages under Settings] → grouped as Manage, Administration, Account; what an account may not do is not offered.
