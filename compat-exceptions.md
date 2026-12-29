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
| Tags inside tags | `parent` is always `null` and `children` empty; another `parent` is refused (400). Imported ones stand next to each other | Not implemented |
| Accounts | The only active superuser cannot be deleted, deactivated or demoted (400) | Nobody would be left who can manage users |
| Request bodies | JSON only, except for `POST /api/token/` (also forms, as documented upstream) and `post_document`; others get 415 | A form cannot say whether `3` is a number or a title |
| Passwords | Minimum 8 characters, not numeric-only, not the username | Replaces Django's validator set |
| Managing users and groups | An account that is not superuser can only grant permissions it has, add users to groups it belongs to, and set passwords of users with no more permissions than itself (403 otherwise) | `change_user` or `change_group` would otherwise amount to every permission |
| Owner and permissions | Only the owner (or a superuser) can change them, also with `PATCH`; someone with change permission gets 403 | Otherwise one shared document could be taken over |
| Trash | `POST /api/trash/` needs `delete_document`; restoring needs change permission, emptying needs to be the owner | Deleting for good cannot be undone |
| Secrets in `mail_accounts` and `config` | Answered as `**********`; sending that back keeps the stored value | Nobody needs to read them again |
| `ui_settings` | Has one more key, `about` (version and address of the source code) | The licence wants users to be able to get the source |
| Thumbnails | WebP with loss, 500 pixels wide | A tenth of the size |
| `config` | Of the settings of paperless-ngx only `app_title`, `mode` and `language` do something; the others are stored. `filename_format`, `empty_trash_delay`, `consumer_recursive` and `consumer_subdirs_as_tags` are added (environment variables upstream). Values that cannot be used are refused (400). Superusers also get `environment` and `ocr_languages`, which are facts, not settings | What a setting promises has to happen; the settings page of the web UI uses it |
| Resetting a user's password (administrator, `user passwd`) | Also revokes the user's API tokens | A stolen token would survive the reset |
| `all` in document lists (API v10) | Omitted when more than 10 000 documents match; versions < 10 always include it | Upstream deprecated `all` in v10; building it for huge results dominated list latency |
| Sorting by a name or title | Accents make no difference ("Österreich" stands among the O) and numbers count by their value ("Invoice 2" before "Invoice 10"); upstream sorts by the lower-case text | Lists are read by people; the page a document is on is up to the server |
| `status` and `task_id` of tasks | Can be given more than once: any of them | The web UI lists failed and revoked tasks together, and follows many uploads with one request |
| `created` for API versions < 9 | `YYYY-MM-DDT00:00:00Z` | Documents carry a date, not a time |
| Correspondents and document types with an empty `match` | Found by themselves, as with `matching_algorithm` 6, unless it is 0. Tags and storage paths like that are suggested. The API answers what was stored | Upstream such a rule never matches; most clients make labels that way |
| `GET /api/documents/{id}/suggestions/` | Has one more key, `new_correspondent`: a company in the text that is no correspondent yet, or `null` | Made with one click |
| `bulk_edit` | Has one more `method`, `fill_in`: what the rules and the archive say about the documents, where nothing was chosen yet. `affected_documents` are those that got something | Upstream that needs the command `document_retagger` |
| Document versions (`update_version`, `merge_as_versions`, `versions/{id}`, `?version=`) | Every document has exactly one (root) version; the endpoints answer 400 | File versioning is out of v1 scope |
| `run_zone_ocr`, OCR templates, share link bundles, `email` | Routes exist; actions answer 400 / objects are stored only | Dropped features |
| `X-Version` / `pngx_version` | Reports `3.6.0` (override with `PAPERLESS_COMPAT_VERSION`); real version in `X-Whitepaper-Version` | Clients gate features on the paperless-ngx version |
| Search (`query`) | SQLite FTS5 syntax subset (phrases, AND/OR/NOT, `prefix*`, `field:`), not Tantivy syntax; `text`/`title_search` supported. A word also finds longer ones that begin with it ("Rechnung": "Rechnungen"), upstream those with the same stem; phrases in quotes and what follows NOT are taken literally | Different engine |
| `result` and `result_data` of tasks | A task that succeeded may say what did not work, such as a page that could not be read: in `result` on further lines, and as `notes` in `result_data` | Upstream only logs it |
| API tokens in exporter bundles | Not exported by paperless-ngx, so migrated clients sign in again | Upstream limitation |
| Storage path / filename templates | `{var}`, `{{ var }}` and un-nested `{% if var %}…{% else %}…{% endif %}`, with the variables of paperless-ngx except `custom_fields`, `tag_name_list` and the parts of `document`; no filters, loops or `elif`. Others are refused (400), and named when they come with an import | Subset implemented |
| Barcodes, ASN separator pages, mail fetching, OIDC | Not implemented | Deliberately dropped |
| `POST /api/trash/` with `"documents": []` | Does nothing | A lost selection must not delete the whole trash; without `documents` it is all of it, as upstream |

## Verified against a real paperless-ngx 3.6.0

`scripts/e2e_compare.py` runs one scenario (205 observations: auth, taxonomy, custom fields, uploads of images / scans / text
PDFs / notes, tasks in API v9 and v10, 40 filter and search queries, edits, notes, share links, bulk and PDF operations,
permissions for a second user, trash, statistics, config, stubs) against a real paperless-ngx 3.6.0 container and against
whitepaper, then compares HTTP status codes, response shapes (every JSON key path and type) and selected values.
`scripts/e2e_ui.cjs` drives the web UI in headless Chromium (more than 80 checks). The real instance was started with
`ghcr.io/paperless-ngx/paperless-ngx:3.6.0` + Redis; its OpenAPI schema (100 paths) was used for the route check, and its
`document_exporter` output was imported into whitepaper (15/15 documents, files byte-identical, users, permissions, custom
fields, saved views and share links matched, Django password hashes accepted).

Result of the last run (2026-12-27): **181 of 205 observations identical**. The remaining differences are deliberate or inherent:

| Observation | paperless-ngx | whitepaper | Why |
|---|---|---|---|
| `created` found in text as ISO date (`2024-03-15`) | falls back to today | uses the date | upstream's DMY date order skips ISO dates; German `15.03.2024` is detected by both |
| `page_count` of images / text files | `null` | number | we count pages for everything |
| `id__none` filter | ignored | applied | upstream has no such filter |
| A phrase in quotes ("Sehr geehrte") | also finds "Sehr geehrter" | finds the phrase only | whoever writes quotes wants the very words |
| `Range` requests on downloads | full 200 response | 206 partial | we support ranges |
| Document edit operations (`rotate`, `delete_pages`, `merge`, …) | create a new *version* of the document | modify in place / create new documents; `rotate` does not run OCR again, `delete_originals` needs `delete_document` | document versions are out of scope |
| `profile.auth_token` | the token string | `null` | tokens are stored hashed |
| `GET /api/` with a version header | 406 (redirect to the schema viewer) | 200 with the endpoint list | harmless |
| Permission-denied bodies of bulk operations | plain text | `{"detail": …}` | same status code |

Routes: of the 100 paths in the real OpenAPI schema all are present; 14 belong to features whitepaper does not have (AI
suggestions, chat, zone OCR, OCR templates, document versions, mail processing, OAuth, social accounts, share-link bundles) and
answer 400 with an explanation instead of 404.
