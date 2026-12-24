# Proposal

## Why

The app could read, search, file and label, but for everything else the user had to open the web page: custom fields, page tools, several
documents at once, share links, permissions, administration, the account. Each new feature of the web UI widened that gap without
anybody noticing. The app is to be a full way of using whitepaper, and to stay one.

## What Changes

- A rule of the project (`openspec/project.md`): everything that works in the web UI works in the app and is possible to do from there.
- A test in the web UI's own suite that compares both sources and fails until the app has what the web UI gained.
- App, documents: storage path, serial number and custom fields when editing, suggestions, going through a list, several documents at once,
  turning, deleting, splitting, merging, cutting and cleaning up pages, reading the text again, share links, permissions, similar documents,
  saving files and ZIPs, deleting notes.
- App, finding: conditions on custom fields, "without", more orders, searches with operators, completing words, saving views, and views that only the server
  can apply.
- App, managing: labels with matching rules, custom fields, saved views, share links.
- App, administration: users and groups, the server's backup, settings and state, tasks, import from paperless-ngx.
- App, account: profile, password, two-factor authentication, browsers, phones, API token.
- App, taste: accent colour, date and time format, first page, order and length of the start page, more facts in lists.
- Paired phones do what their port does not serve at the server's ordinary address, with the same key and token. The port itself stays as narrow as it was.
- Server: a current password that a client sends along is checked, also from the app; a phone that generates a new API token stays signed in.

## Capabilities

### New Capabilities
- `mobile/management`: what is managed on the server from the app, and that the app keeps up with the web UI.

### Modified Capabilities
None are archived yet; the delta below adds requirements to a capability introduced by `bootstrap-whitepaper`.
- `auth`: confirming the password from the app, and new API tokens.

## Impact

- App: `mobile/app/src/ctl/{panel,manage,papers,server,account}.rs`, `mobile/app/ui/panel.slint`, `mobile/core/src/{api,sync,store,views}.rs`; the library's database gets a
  column (upgraded by itself). No new dependency.
- Server: `src/api/{misc,account}.rs`. No change of the API's shape.
- Web UI: `frontend/src/parity.test.ts` with `mobile/parity.json`; nothing that is shipped.
