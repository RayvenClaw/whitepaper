## ADDED Requirements

### Requirement: Route parity
The server SHALL expose every path and HTTP method present in the target paperless-ngx OpenAPI schema under `/api/`, including trailing-slash forms, and SHALL accept requests with or without `Accept: application/json; version=N`.

#### Scenario: Core routes exist
- **WHEN** a client calls any of `/api/documents/`, `/api/tags/`, `/api/correspondents/`, `/api/document_types/`, `/api/storage_paths/`, `/api/custom_fields/`, `/api/saved_views/`, `/api/tasks/`, `/api/users/`, `/api/groups/`, `/api/ui_settings/`, `/api/statistics/`, `/api/status/`, `/api/search/autocomplete/`, `/api/share_links/`, `/api/trash/`, `/api/workflows/`, `/api/mail_accounts/`, `/api/mail_rules/`, `/api/config/`, `/api/profile/`, `/api/remote_version/`, `/api/schema/`
- **THEN** the response is never 404/405 for a method the upstream schema allows

#### Scenario: Unsupported feature degrades gracefully
- **WHEN** a client calls a route for a dropped feature (e.g. `/api/mail_rules/`)
- **THEN** the server returns a schema-valid response (e.g. an empty paginated list), not an error

### Requirement: Stub conformance
Every stubbed endpoint (dropped features such as mail accounts/rules and workflows) SHALL be covered by the conformance suite for status codes, pagination envelope, and response shape, and SHALL accept writes upstream accepts (storing them without acting on them).

#### Scenario: Stub round trip
- **WHEN** a client creates a workflow via `POST /api/workflows/` and lists workflows
- **THEN** the stored object is returned with a schema-valid shape

### Requirement: API versioning headers
Every `/api/` response SHALL include `X-Api-Version` (negotiated version) and `X-Version` (server version), and SHALL support API versions from 1 up to the target version.

#### Scenario: Version negotiation
- **WHEN** a client sends `Accept: application/json; version=5`
- **THEN** the response carries `X-Api-Version: 5` and the version-5 field set

#### Scenario: Unsupported version
- **WHEN** the client requests a version above the maximum
- **THEN** the server responds 406

### Requirement: Pagination envelope
List endpoints SHALL return `{count, next, previous, all, results}` with absolute `next`/`previous` URLs, honouring `page`, `page_size` (default 25, max 100000), and `ordering` (including `-` prefix and multiple comma-separated keys).

#### Scenario: Paging
- **WHEN** 60 documents exist and the client requests `?page=2&page_size=25`
- **THEN** `count` is 60, `results` has 25 items, `all` lists all matching IDs, and `previous`/`next` are set

### Requirement: Filter parity
List endpoints SHALL support the upstream filter vocabulary (`field`, `field__id`, `field__id__in`, `field__id__none`, `__iexact`, `__icontains`, `__istartswith`, `__gt/__gte/__lt/__lte`, `__isnull`, `tags__id__all`, `is_in_inbox`, `created__date__gt`, `added__date__lt`, `title_content`, `query`, `more_like_id`, `custom_field_query`, `fields`, `truncate_content`, …).

#### Scenario: Combined filters
- **WHEN** a client requests `/api/documents/?tags__id__all=1,2&correspondent__id__none=5&created__date__gt=2024-01-01`
- **THEN** only documents with both tags, not from correspondent 5, created after the date are returned

### Requirement: Response shape fidelity
JSON field names, types, nullability, date formats (ISO-8601, `created` as date or datetime per version), and error bodies (`{"field": ["msg"]}`, `{"detail": "msg"}`) SHALL match upstream for the negotiated version.

#### Scenario: Validation error
- **WHEN** a client POSTs a tag without `name`
- **THEN** the server returns 400 with `{"name": ["This field is required."]}`

### Requirement: Conformance suite
The repository SHALL contain an automated suite derived from the upstream OpenAPI schema that fails the build when a path, method, parameter, or response field is missing, unless listed in `compat-exceptions.md`.

#### Scenario: Schema drift detected
- **WHEN** upstream adds a field to the documents serializer and the suite is re-run
- **THEN** CI fails until the field is implemented or documented as an exception

### Requirement: Real client compatibility
The project SHALL be verified against Paperless Mobile (Android), Swift Paperless (iOS), and the Home Assistant paperless-ngx integration.

#### Scenario: Mobile app login and browse
- **WHEN** a mobile app is pointed at whitepaper and logs in
- **THEN** it lists documents, opens previews, edits metadata, and uploads a scan without errors
