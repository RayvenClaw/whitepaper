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

### Requirement: Filters and saved views
The document list SHALL filter by text, several tags, missing tag/correspondent/type/storage path, excluded tags, document date range and one custom field condition, keep all filters in the URL, and store them as paperless-ngx filter rules. Rules of a saved view without a form field SHALL still be applied and shown; rules the server cannot apply SHALL be named as not applied. A search SHALL sort by relevance unless the user chose another order.

#### Scenario: View from another client
- **WHEN** a saved view has a rule the filter form does not offer, e.g. "correspondent is one of"
- **THEN** the list applies it and shows it as an active filter

### Requirement: Reviewing documents
A document opened from a list SHALL offer the previous and next one of that list, saving and moving on in one step, and removing the inbox tag; suggestions from the matching rules SHALL be applied with one click. Leaving with unsaved input SHALL ask first.

#### Scenario: Unsaved title
- **WHEN** a user changes the title and follows a link without saving
- **THEN** the UI asks, and stays with the input intact if the user declines

### Requirement: File tools and sharing
The UI SHALL offer turning, deleting, splitting and merging pages and reading the text again, each asking first where the stored file or text changes; share links with an end date that can be listed and revoked; and permissions of documents, users and groups within what the server lets the account grant.

#### Scenario: Turned scan
- **WHEN** a user turns the pages of a scanned PDF
- **THEN** the preview shows them turned and the text stays searchable

### Requirement: Cutting pages to the paper
Where the server proposes a cut, the UI SHALL show the page as it is with the outline of the cut next to the result, on the upload page and on the document's page, and offer to accept it, adjust it or leave the page as it is. The file tools SHALL offer cutting any scanned page by its four corners (by pointer and by keyboard), changing a cut and undoing it.

#### Scenario: Just uploaded
- **WHEN** a user uploads a photo of a sheet on a table and accepts the proposal
- **THEN** the preview and the thumbnail show the sheet alone

### Requirement: Scanning with the camera
The UI SHALL turn several photographed or chosen pictures into one PDF in the browser and upload it like any other file. Pages SHALL be reorderable, turnable, croppable (by pointer and by keyboard), replaceable and removable before saving. Leaving with unsaved pages SHALL ask first, and a failed upload SHALL keep them.

#### Scenario: Letter of two pages
- **WHEN** a user photographs two pages and saves them
- **THEN** one document with two pages is created and its text is searchable

#### Scenario: Connection lost
- **WHEN** the upload of a scan fails
- **THEN** the pages stay on the screen and can be saved again

### Requirement: Lean and accessible
Initial JS SHALL be ≤ 150 KB gzipped, routes code-split, UI keyboard-navigable (WCAG 2.2 AA), light/dark themes, English strings via a simple catalog designed for later i18n.

#### Scenario: Budget
- **WHEN** CI builds the frontend
- **THEN** the build fails if the initial bundle exceeds the budget

### Requirement: Theme and sign-in experience
The UI SHALL offer System, Light and Dark themes (applied before first paint, remembered per browser and per account via the `dark_mode` UI setting), a sign-in flow with an authentication-code step for accounts with 2FA, and settings screens for profile, password, two-factor setup (QR code, manual key, one-time recovery codes), active sessions, appearance and API token.

#### Scenario: Theme persists
- **WHEN** a user picks Dark and reloads the page
- **THEN** the page renders dark without a flash of the light theme

#### Scenario: Two-factor sign-in
- **WHEN** a user with 2FA enters a correct password
- **THEN** the form asks for an authentication code or recovery code before signing in

### Requirement: API-only data access
The SPA SHALL use only the public compat API.

#### Scenario: Dogfooding
- **WHEN** an SPA feature needs data
- **THEN** no private endpoint is added; the compat API is extended instead
