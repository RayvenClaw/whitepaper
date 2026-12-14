## ADDED Requirements

### Requirement: Document CRUD and files
The server SHALL support document list/retrieve/update/delete and file endpoints `download/` (`?original=true|false`), `preview/`, `thumb/`, with correct `Content-Type`, `Content-Disposition`, HTTP range requests, and ETag/Last-Modified caching.

#### Scenario: Download original
- **WHEN** `GET /api/documents/7/download/?original=true`
- **THEN** the unmodified uploaded bytes are returned with the original filename

#### Scenario: Conditional thumbnail
- **WHEN** a client repeats `GET /thumb/` with `If-None-Match`
- **THEN** the server returns 304

### Requirement: Document fields
Documents SHALL carry `title, content, correspondent, document_type, storage_path, tags, created, created_date, modified, added, archive_serial_number, original_file_name, archived_file_name, owner, user_can_change, is_shared_by_requester, notes, custom_fields, page_count, mime_type, permissions` (with `full_perms`).

#### Scenario: Patch metadata
- **WHEN** `PATCH /api/documents/7/` with `{"tags":[1,3],"correspondent":2}`
- **THEN** the document updates and `modified` advances

### Requirement: Metadata, suggestions, next ASN
`/metadata/`, `/suggestions/`, and `/api/documents/next_asn/` SHALL be implemented; suggestions SHALL come from the matching engine.

#### Scenario: Next ASN
- **WHEN** the highest ASN is 41
- **THEN** `next_asn` returns 42

### Requirement: Notes, history, share links
Document notes (`/notes/`), audit history (`/history/`), and share links (`/api/share_links/` + public `/share/<slug>`) SHALL be supported; expired share links SHALL return 404.

#### Scenario: Public share link
- **WHEN** a share link with a 1-day expiry is opened unauthenticated within a day
- **THEN** the file is served without exposing other documents

### Requirement: Bulk operations
`/api/documents/bulk_edit/` SHALL support all upstream methods (`set_correspondent, set_document_type, set_storage_path, add_tag, remove_tag, modify_tags, delete, reprocess, set_permissions, modify_custom_fields, merge, split, rotate, delete_pages`) and `bulk_download/` SHALL stream a ZIP. `selection_data/` SHALL return counts per entity for a selection.

#### Scenario: Bulk tag
- **WHEN** bulk_edit `add_tag` is called with documents [1,2,3] and tag 9
- **THEN** all three gain tag 9 in one transaction

### Requirement: PDF page operations
`merge`, `split`, `rotate`, and `delete_pages` SHALL be fully implemented with pure-Rust PDF handling, producing new files/documents and preserving originals unless the request specifies deletion of sources.

#### Scenario: Merge
- **WHEN** bulk_edit `merge` is called with documents [1,2] in that order
- **THEN** a new document is created whose pages are doc 1's followed by doc 2's, with tags/metadata per `metadata_document_id`

#### Scenario: Split and delete pages
- **WHEN** `split` is called with pages `[[1,2],[3]]`
- **THEN** two new documents are created; and `delete_pages` removes the listed pages from a document's archive version

#### Scenario: Rotate
- **WHEN** `rotate` is called with `degrees: 90`
- **THEN** the pages are rotated and the thumbnail and archive file are regenerated

### Requirement: Trash
Deleted documents SHALL move to `/api/trash/` for `EMPTY_TRASH_DELAY` days (default 30), restorable or purgeable via API; purge SHALL delete files.

#### Scenario: Restore
- **WHEN** a trashed document is restored
- **THEN** it reappears with its tags and files intact
