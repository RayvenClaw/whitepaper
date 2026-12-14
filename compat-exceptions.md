# API compatibility exceptions

Deviations from the paperless-ngx REST API that are known and deliberate. Everything not listed here is
expected to behave like upstream (target API version 9; see `openspec/changes/bootstrap-whitepaper`).

| Area | Deviation | Reason |
|---|---|---|
| `GET /api/schema/` | Returns a minimal OpenAPI document (no per-path schema yet) | The conformance suite that consumes the upstream schema is still to be built (task 0.2 / 8.1) |
| Mail, workflows | Objects are stored and returned but never acted on | Dropped features keep their routes (design.md) |
| `GET /api/documents/{id}/history/` | Always `[]` | No audit log in v1 |
| Sessions | Cookie sessions (`wp_session`) are accepted but no endpoint issues them; the SPA uses token auth | SPA is token based |
| `checksum` | SHA-256 (upstream: MD5) | Imports re-hash files; clients treat it as opaque |
| `created` for API versions < 9 | `YYYY-MM-DDT00:00:00Z` | Documents carry a date, not a time |
| Storage path / filename templates | `{var}` and `{{ var }}` placeholders only; no `{% if %}` conditionals | Subset implemented |
| `bulk_edit` `edit_pdf`, `remove_password`, `reprocess` of merged docs | Not implemented | Out of v1 scope |
| Barcodes, ASN separator pages, mail fetching, OIDC, MFA | Not implemented | Deliberately dropped |
