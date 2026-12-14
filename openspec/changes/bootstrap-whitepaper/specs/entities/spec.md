## ADDED Requirements

### Requirement: Taxonomy entities
Tags (with `color, text_color, is_inbox_tag, parent` nesting as in the target version), correspondents, document types, and storage paths SHALL support full CRUD, `document_count`, matching fields (`match, matching_algorithm, is_insensitive`), ownership and permissions, and bulk `bulk_edit_objects/`.

#### Scenario: Inbox tag
- **WHEN** a tag is marked `is_inbox_tag`
- **THEN** new documents receive it and `is_in_inbox=true` filters correctly

### Requirement: Storage path templating
Storage paths and `PAPERLESS_FILENAME_FORMAT` SHALL support the upstream placeholder set (`{correspondent}, {title}, {created_year}, {tag_list}, {asn}`, …) and conditionals; changing a path SHALL rename files atomically and safely.

#### Scenario: Rename on edit
- **WHEN** a document's correspondent changes and the format includes `{correspondent}`
- **THEN** its files move to the new path and no file is lost if the move fails midway

### Requirement: Custom fields
Custom fields SHALL support all upstream data types (`string, url, date, boolean, integer, float, monetary, documentlink, select, longtext`) with validation, and documents SHALL filter via `custom_field_query`.

#### Scenario: Typed validation
- **WHEN** an integer field is set to "abc"
- **THEN** the API returns 400

### Requirement: Saved views and UI settings
`/api/saved_views/` and `/api/ui_settings/` SHALL persist per-user views (filter rules, sort, dashboard/sidebar visibility) with upstream shapes so third-party clients can read them.

#### Scenario: Round trip
- **WHEN** a client saves a view with filter rules and reloads it
- **THEN** the rules are returned unchanged
