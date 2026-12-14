## ADDED Requirements

### Requirement: Embedded SPA
The server SHALL serve a Preact + TypeScript SPA from embedded, pre-compressed assets at `/`, with SPA fallback routing and `PAPERLESS_FORCE_SCRIPT_NAME`/sub-path support.

#### Scenario: Deep link
- **WHEN** a user opens `/documents/12` directly
- **THEN** the SPA loads and shows document 12

### Requirement: Core screens
The UI SHALL provide: login, dashboard (inbox + saved views + stats), document list (table/cards, filters, sorting, bulk actions), document detail (preview, metadata edit, notes, history, share), upload (drag-drop, progress via tasks), entity management (tags, correspondents, types, paths, custom fields), saved views, tasks, settings (profile, tokens), and admin (users, groups, config).

#### Scenario: Upload and edit
- **WHEN** a user drops a PDF
- **THEN** progress is shown, then a link to the new document where metadata can be edited

### Requirement: Lean and accessible
Initial JS SHALL be ≤ 150 KB gzipped, routes code-split, UI keyboard-navigable (WCAG 2.2 AA), light/dark themes, English strings via a simple catalog designed for later i18n.

#### Scenario: Budget
- **WHEN** CI builds the frontend
- **THEN** the build fails if the initial bundle exceeds the budget

### Requirement: API-only data access
The SPA SHALL use only the public compat API.

#### Scenario: Dogfooding
- **WHEN** an SPA feature needs data
- **THEN** no private endpoint is added; the compat API is extended instead
