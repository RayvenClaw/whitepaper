# Proposal

## Why

The web UI had grown page by page: twelve menu entries in one list, a settings page of five tabs with little to set, a backup page
with everything below each other. On phones the filters filled the first screen, tables lost their buttons, and a long tag name made
the document page wider than the screen. What the server does with new documents could only be changed with environment variables and
a restart, while `/api/config/` accepted the same settings and ignored them.

## What Changes

- Menu in groups with icons, an inbox entry and counts of what waits; it can shrink to icons, and entries can be hidden and ordered.
- Settings on pages of their own, in groups, each with an address: appearance, menu and start page, dashboard, document list, document page, new
  documents, inbox and deadlines, memos and letters, share links, profile, security, API access, server.
- New choices: accent colour, text size, spacing, corners, page width, date and time format, first page, order of menu, dashboard and
  columns, columns for custom fields, cards instead of the table, documents per page, side of the preview, what is open on a document's page.
- Settings of the server for administrators: archive name, reading of text and its languages, file names, watched folder, trash.
- `/api/config/` takes effect at once and refuses values that cannot be used.
- Backup page in three tabs; it asks before unsaved settings are left. "Manage" has an address for each list.
- Lists instead of tables on phones, no page wider than the screen, controls level with each other.

## Not taken over

- Dragging entries into order: buttons do it with a pointer, a finger and a keyboard alike.
- Settings that need a restart (ports, folders, number of workers): they stay environment variables.
- Own colours besides the nine offered: these are readable on light and dark, any colour would not be.

## Capabilities

### New Capabilities
- `server-settings`: what administrators change without a restart.

### Modified Capabilities
- `web-ui`: personal settings, menu, lists on phones.

## Impact

- Personal settings stay under the key `whitepaper` of the account's UI settings; what older versions stored is still understood.
- A mode or language of text recognition stored through `/api/config/` by another client did nothing before and applies now.
