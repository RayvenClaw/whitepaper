## ADDED Requirements

### Requirement: Resource budgets
On a reference machine (2 vCPU, 2 GB RAM, SSD) with 100 000 documents, whitepaper SHALL meet: idle RSS ≤ 60 MB (excl. the on-demand OCR worker, which exits when idle), cold start ≤ 1 s to serving, Docker image ≤ 80 MB compressed (including OCR models; measured 50.8 MB compressed / 173 MB on disk on 2026-12-14 with debian:trixie-slim, so the original 250 MB target was tightened), document list page (25) p95 ≤ 50 ms, full-text search p95 ≤ 150 ms, thumbnail fetch p95 ≤ 10 ms.

#### Scenario: Benchmark gate
- **WHEN** the nightly benchmark exceeds a budget by >10%
- **THEN** CI fails and reports the regression

### Requirement: OCR throughput and accuracy
On the reference machine, neural OCR of an A4 300-dpi page SHALL complete in ≤ 5 s CPU time, and a benchmark corpus of clean scans, photos and receipts SHALL reach a character error rate ≤ 3% on the default language pack; both are CI-tracked and revised from the first measurement.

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
