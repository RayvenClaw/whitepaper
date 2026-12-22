# Spec Delta

## ADDED Requirements

### Requirement: Import of a phone backup
`whitepaper import` SHALL accept a backup file written by the Android app, encrypted or not, as well as an export directory, with the same checks.

#### Scenario: Server lost
- **WHEN** a phone backup is imported into an empty data directory
- **THEN** the documents have their numbers, metadata, notes and files, and are searchable
