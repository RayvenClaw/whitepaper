# Spec Delta

## ADDED Requirements

### Requirement: Choosing how a scan looks
The file tools of a document with scanned pages SHALL offer to clean them up, with a preview of each look, for all pages or one, and to undo it. The
bulk actions of the document list SHALL offer the same for the selected documents.

#### Scenario: Comparing
- **WHEN** the dialog is open and another look is chosen
- **THEN** the page is shown that way before anything is changed

#### Scenario: Only text
- **WHEN** a document has no scanned pages
- **THEN** its page offers no clean-up
