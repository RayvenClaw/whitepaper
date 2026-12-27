# Spec Delta

## ADDED Requirements

### Requirement: Words as people write them
A search with "ss" SHALL also find "ß" and the other way round. Custom fields with choices SHALL be found by the label of the choice, and texts of several lines by the words on each.

#### Scenario: Street
- **WHEN** somebody searches for "Hauptstrasse"
- **THEN** documents with "Hauptstraße" are found
