# Spec Delta

## ADDED Requirements

### Requirement: Labels for new documents
Uploads, scans and written documents SHALL offer tags, correspondent, type and date, filled with the account's defaults.

#### Scenario: Default tag
- **WHEN** a default tag is set and a file is dropped on any page
- **THEN** the document has this tag

### Requirement: Deadlines
With a date field chosen, the dashboard SHALL list the documents whose date is next, including those missed in the last two weeks.

#### Scenario: Due today
- **WHEN** a document's date is today
- **THEN** it is listed as "Today"
