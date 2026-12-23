## ADDED Requirements

### Requirement: Upload endpoint
`POST /api/documents/post_document/` (multipart: `document`, optional `title, created, correspondent, document_type, storage_path, tags[], archive_serial_number, custom_fields`) SHALL enqueue ingestion and return the task UUID as a JSON string with 200.

#### Scenario: Upload from phone
- **WHEN** a PDF is posted
- **THEN** a task id is returned in <100 ms, `/api/tasks/?task_id=<id>` reports PENDING→STARTED→SUCCESS and `related_document` is set on success

### Requirement: Supported formats
The server SHALL ingest PDF, PNG, JPEG, TIFF, WebP, GIF, BMP, plain text and Markdown natively, and Office/ODF/email formats only when optional converters are present (otherwise fail the task with a clear message).

#### Scenario: Unsupported format
- **WHEN** a `.docx` is uploaded and no converter is installed
- **THEN** the task ends in FAILURE with a message naming the missing converter

### Requirement: Local OCR with Tesseract
Text extraction from images and scanned pages SHALL use Tesseract (LSTM engine) running locally with no network access. `PAPERLESS_OCR_LANGUAGE` SHALL select the languages (e.g. `deu+eng`); the container SHALL ship German and English data and allow more at build time. Word-level confidence SHALL be recorded per page.

#### Scenario: German document
- **WHEN** a scan of a German invoice containing "Büroschränke", "Grüßen" and "1.249,00 €" is uploaded with `deu+eng`
- **THEN** the extracted text contains those words with their umlauts, ß and €, and a search for "buroschranke" finds the document

#### Scenario: Offline operation
- **WHEN** the container has no network access and a photo of a receipt is uploaded
- **THEN** its text is extracted successfully and no outbound connection is attempted

#### Scenario: Language pack missing
- **WHEN** `PAPERLESS_OCR_LANGUAGE` names a language Tesseract does not have installed
- **THEN** startup fails with a message listing the installed languages

#### Scenario: Tesseract missing
- **WHEN** the `tesseract` binary is not installed
- **THEN** documents are still stored, text extraction is skipped and a warning is logged

### Requirement: Every image becomes a searchable PDF
Every ingested image, and every scanned PDF page lacking a text layer, SHALL be turned into a searchable PDF archive copy consisting of the page image plus an invisible text layer positioned from detected word boxes. The original file SHALL be kept unmodified and remain downloadable via `?original=true`.

#### Scenario: JPEG photo
- **WHEN** a JPEG of a letter is uploaded
- **THEN** `?original=false` returns a PDF in which the text is selectable and searchable at the correct positions, `?original=true` returns the untouched JPEG, and `content` holds the recognised text

#### Scenario: Multi-page TIFF
- **WHEN** a 3-page TIFF is uploaded
- **THEN** the archive PDF has 3 pages in order, each with its own text layer

#### Scenario: Scanned PDF
- **WHEN** a PDF containing only page images is uploaded
- **THEN** the embedded images are reused (no re-encode loss) and a text layer is added; pages with no embedded image are rasterised before OCR

### Requirement: Born-digital PDFs skip OCR
PDFs whose text layer is sufficient SHALL use that text without running OCR, honouring `PAPERLESS_OCR_MODE` (`skip`, `redo`, `force`, `off`) with bounded concurrency.

#### Scenario: Text-layer PDF
- **WHEN** a PDF with a text layer is uploaded
- **THEN** no OCR model is invoked and ingestion completes

#### Scenario: Forced redo
- **WHEN** `PAPERLESS_OCR_MODE=force` and a text-layer PDF is uploaded
- **THEN** OCR runs and its text replaces the extracted text

### Requirement: Orientation and quality handling
The OCR pipeline SHALL correct page rotation (90/180/270 degrees) and moderate skew before recognition, and SHALL record per-page confidence so low-confidence pages can be found.

#### Scenario: Upside-down scan
- **WHEN** a scan is uploaded rotated 180 degrees
- **THEN** the archive PDF is upright and the text is recognised correctly

### Requirement: Pages that do not fit are proposed for cutting
For every ingested image and every PDF page that is one picture, the server SHALL look for paper that does not fill the picture (a sheet on another background, black margins) and for lines of text that run crooked, and SHALL store the four corners of the part to keep as a proposal. It SHALL NOT cut anything unasked, SHALL NOT propose cutting along frames, tables or pictures on a page that fits, and SHALL leave pages of real text alone. `GET /api/documents/{id}/crops/` lists proposals and cuts; `POST` with corners cuts a page, with `null` it turns a proposal down or undoes a cut. A cut changes the archive version, its text and the thumbnail only: the original file stays as it was sent, other pages keep their content, and reading the text again keeps the cut. Cuts follow their pages when pages are turned or deleted, and are part of `export` and `import`.

#### Scenario: Photo of a letter
- **WHEN** a photo of a letter on a table is uploaded, as an image or inside a PDF
- **THEN** the document is stored whole with a proposal; after accepting it the archive version shows the letter alone, upright and rectangular, and the text is recognised from it

#### Scenario: Page that fits
- **WHEN** a clean scan with a framed table is uploaded
- **THEN** nothing is proposed

#### Scenario: Undo
- **WHEN** a cut is undone
- **THEN** the archive version shows the whole page again, and the same cut is not proposed a second time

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
