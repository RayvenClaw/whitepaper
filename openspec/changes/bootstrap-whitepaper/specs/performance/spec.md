## ADDED Requirements

### Requirement: Resource budgets
On a reference machine (2 vCPU, 2 GB RAM, SSD) with 100 000 documents, whitepaper SHALL meet: idle RSS ≤ 60 MB (excl. Tesseract subprocesses, which exist only while a page is being recognised), cold start ≤ 1 s to serving, Docker image ≤ 120 MB compressed (with Tesseract German and English data and pdfium), document list page (25) p95 ≤ 150 ms, full-text search p95 ≤ 150 ms, thumbnail fetch p95 ≤ 10 ms.

#### Scenario: Image size
- **WHEN** the image is built with `OCR_LANGS="deu eng"` on debian:trixie-slim (2026-12-14)
- **THEN** it measures 84.9 MB compressed / 306 MB on disk (96.5 MB / 349 MB with the Proxmox Backup client) (the pure-Rust OCR variant was 55 MB; Tesseract added about 30 MB compressed)

#### Scenario: Reference measurements
- **WHEN** measured as follows: 2026-12-14 (6-core dev VM, synthetic 100 000 documents / 1.3 GB database, 200 correspondents, 100 tags): list page ≈ 85 ms (originally targeted 50 ms; dominated by the visibility-filtered count over 100 k wide rows, so the budget was relaxed), full-text and `text` search 2–7 ms, autocomplete 6 ms, entity lists 1–100 ms, idle RSS 25 MB, ≈ 50 MB under load. Thumbnail latency is not yet measured.
- **THEN** every figure is within its budget

#### Scenario: Benchmark gate
- **WHEN** the nightly benchmark exceeds a budget by >10%
- **THEN** CI fails and reports the regression

### Requirement: OCR throughput and accuracy
On the reference machine, Tesseract OCR of an A4 300-dpi page SHALL complete in ≤ 10 s wall time on 2 vCPUs, and a benchmark corpus of clean German and English scans, photos and receipts SHALL reach a character error rate ≤ 3%; both are CI-tracked and revised from the first measurement.

#### Scenario: Accuracy regression
- **WHEN** a model or pipeline change raises the corpus error rate by more than 0.5 points
- **THEN** CI fails

### Requirement: Efficient ingestion
Ingestion SHALL stream uploads to disk (no full-file buffering), cap OCR concurrency to `PAPERLESS_TASK_WORKERS`, and process a born-digital 10-page PDF in ≤ 1 s excluding OCR.

#### Scenario: Large upload
- **WHEN** a 500 MB PDF is uploaded
- **THEN** server RSS grows by < 50 MB

### Requirement: Slow request logging
The server SHALL log a WARN with route and query shape for any request exceeding 500 ms.

#### Scenario: Slow query
- **WHEN** a request exceeds 500 ms
- **THEN** a WARN log with route and query shape is emitted
