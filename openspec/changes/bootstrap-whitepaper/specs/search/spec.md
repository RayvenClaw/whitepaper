## ADDED Requirements

### Requirement: Full-text search
`GET /api/documents/?query=<q>` SHALL perform ranked full-text search (title, content, correspondent, type, tags, notes, custom fields) supporting phrases, `AND/OR/NOT`, prefix `*`, field queries (`correspondent:`, `tag:`, `created:`), and return `__search_hit__` (`score, highlights, rank`) per result; it SHALL combine with all other filters.

#### Scenario: Phrase and filter
- **WHEN** `?query="annual report"&tags__id__all=3`
- **THEN** only matching documents with tag 3 return, ranked by relevance

### Requirement: Autocomplete
`GET /api/search/autocomplete/?term=<t>&limit=N` SHALL return a JSON array of completion strings.

#### Scenario: Prefix
- **WHEN** term is `inv`
- **THEN** results include `invoice`, ordered by frequency

### Requirement: More like this
`?more_like_id=<id>` SHALL return documents similar to the given one.

#### Scenario: Similar invoices
- **WHEN** requested for an invoice
- **THEN** other invoices from the same correspondent rank above unrelated documents

### Requirement: Index consistency
The index SHALL be updated in the same transaction as the document row, and `document_index reindex` (CLI) SHALL rebuild it.

#### Scenario: Immediate visibility
- **WHEN** a document finishes ingestion
- **THEN** it is searchable on the next request
