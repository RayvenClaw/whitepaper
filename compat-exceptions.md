# API compatibility exceptions

Deviations from the paperless-ngx REST API that are known and deliberate. Everything not listed here is
expected to behave like upstream (target: paperless-ngx 3.6.0, API v10, verified against its source; see `openspec/changes/bootstrap-whitepaper`).

| Area | Deviation | Reason |
|---|---|---|
| `GET /api/schema/` | Returns a minimal OpenAPI document (no per-path schema yet) | The conformance suite that consumes the upstream schema is still to be built (task 0.2 / 8.1) |
| Mail, workflows | Objects are stored and returned but never acted on | Dropped features keep their routes (design.md) |
| `GET /api/documents/{id}/history/` | Always `[]` | No audit log in v1 |
| Sessions | The SPA signs in with `POST /api/auth/login/` (HttpOnly cookie) instead of allauth's headless endpoints; `/api/token/` is unchanged | Different web-UI auth stack |
| Two-factor | TOTP + recovery codes only (no WebAuthn); Basic auth is refused for accounts with 2FA | Smaller surface; Basic auth cannot carry a code |
| Passwords | Minimum 8 characters, not numeric-only, not the username | Replaces Django's validator set |
| `checksum` | SHA-256 (upstream: MD5) | Imports re-hash files; clients treat it as opaque |
| `all` in document lists (API v10) | Omitted when more than 10 000 documents match; versions < 10 always include it | Upstream deprecated `all` in v10; building it for huge results dominated list latency |
| `created` for API versions < 9 | `YYYY-MM-DDT00:00:00Z` | Documents carry a date, not a time |
| Document versions (`update_version`, `merge_as_versions`, `versions/{id}`, `?version=`) | Every document has exactly one (root) version; the endpoints answer 400 | File versioning is out of v1 scope |
| `run_zone_ocr`, OCR templates, share link bundles, `email` | Routes exist; actions answer 400 / objects are stored only | Dropped features |
| `X-Version` / `pngx_version` | Reports `3.6.0` (override with `PAPERLESS_COMPAT_VERSION`); real version in `X-Whitepaper-Version` | Clients gate features on the paperless-ngx version |
| Search (`query`) | SQLite FTS5 syntax subset (phrases, AND/OR/NOT, `prefix*`, `field:`), not Tantivy syntax; `text`/`title_search` supported | Different engine |
| API tokens in exporter bundles | Not exported by paperless-ngx, so migrated clients sign in again | Upstream limitation |
| Storage path / filename templates | `{var}`, `{{ var }}` and un-nested `{% if var %}…{% else %}…{% endif %}`; no filters, loops or `elif` | Subset implemented |
| `bulk_edit` `edit_pdf`, `remove_password`, `reprocess` of merged docs | Not implemented | Out of v1 scope |
| Barcodes, ASN separator pages, mail fetching, OIDC, MFA | Not implemented | Deliberately dropped |
