## ADDED Requirements

### Requirement: Resource budgets
On a reference machine (2 vCPU, 2 GB RAM, SSD) with 100 000 documents, whitepaper SHALL meet: idle RSS ≤ 60 MB (excl. OCR children), cold start ≤ 1 s to serving, Docker image ≤ 250 MB compressed (including tesseract + English data; initial target, validated by the first Docker build and revised from measurement if unattainable), document list page (25) p95 ≤ 50 ms, full-text search p95 ≤ 150 ms, thumbnail fetch p95 ≤ 10 ms.

#### Scenario: Benchmark gate
- **WHEN** the nightly benchmark exceeds a budget by >10%
- **THEN** CI fails and reports the regression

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
