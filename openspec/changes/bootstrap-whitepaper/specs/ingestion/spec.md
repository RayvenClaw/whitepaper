## ADDED Requirements

### Requirement: Upload endpoint
`POST /api/documents/post_document/` (multipart: `document`, optional `title, created, correspondent, document_type, storage_path, tags[], archive_serial_number, custom_fields`) SHALL enqueue ingestion and return the task UUID as a JSON string with 200.

#### Scenario: Upload from phone
- **WHEN** a PDF is posted
- **THEN** a task id is returned in <100 ms, `/api/tasks/?task_id=<id>` reports PENDING→STARTED→SUCCESS and `related_document` is set on success

### Requirement: Supported formats
The server SHALL ingest PDF, PNG, JPEG, TIFF, WebP, GIF, BMP, plain text and Markdown natively, and Office/ODF/email formats only when optional converters are present (otherwise fail the task with a clear message).

#### Scenario: Image to searchable PDF
- **WHEN** a JPEG scan is uploaded
- **THEN** text is OCR'd, content is indexed, and a PDF archive copy is produced

### Requirement: Text extraction and OCR
The pipeline SHALL use an embedded PDF text layer when sufficient, otherwise run OCR (`tesseract`) using `PAPERLESS_OCR_LANGUAGE`, honouring `PAPERLESS_OCR_MODE` (`skip`, `redo`, `force`, `off`), with bounded concurrency.

#### Scenario: Born-digital PDF
- **WHEN** a PDF with a text layer is uploaded
- **THEN** OCR is skipped and ingestion completes without invoking tesseract

### Requirement: Duplicate detection
The server SHALL reject a file whose SHA-256 matches an existing (non-trashed) document, failing the task with the existing document's identifier.

#### Scenario: Re-upload
- **WHEN** the same file is uploaded twice
- **THEN** the second task ends in FAILURE with a "duplicate of #N" message

### Requirement: Consume directory
A filesystem watcher SHALL ingest files dropped into `PAPERLESS_CONSUMPTION_DIR` (inotify with polling fallback), optionally recursive with subdirectory-as-tags, ignoring partial writes and patterns in `PAPERLESS_CONSUMER_IGNORE_PATTERNS`.

#### Scenario: Scanner drop
- **WHEN** a scanner writes `scan.pdf` into the folder
- **THEN** after the file is stable it is ingested and removed (or kept if `CONSUMER_DELETE_DUPLICATES`/policy says so)

### Requirement: Automatic matching
On ingest, tags, correspondent, document type, and storage path with matching algorithms (`none, any, all, literal, regex, fuzzy, auto`) SHALL be assigned; `auto` SHALL use a pure-Rust in-process classifier (no external ML runtime) trained from existing documents, persisted in the database, and retrained in the background after tag/correspondent/type/path changes.

#### Scenario: Auto classification
- **WHEN** 50 invoices from one correspondent are tagged and a similar new invoice is ingested with algorithm `auto`
- **THEN** the same correspondent and tag are suggested/assigned without a literal or regex rule

#### Scenario: Regex match
- **WHEN** a correspondent has regex `ACME\s+GmbH` and content contains "ACME  GmbH"
- **THEN** that correspondent is assigned

### Requirement: Tasks API
`/api/tasks/` SHALL list tasks with upstream fields and filters, and `/api/tasks/acknowledge/` SHALL mark them acknowledged. Task state SHALL survive restarts; interrupted tasks SHALL be re-queued.

#### Scenario: Crash recovery
- **WHEN** the process is killed mid-OCR and restarted
- **THEN** the task is retried and finishes
