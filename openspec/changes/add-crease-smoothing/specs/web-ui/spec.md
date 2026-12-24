# Spec Delta

## ADDED Requirements

### Requirement: Choosing to smooth out creases
The dialog to clean up a scan SHALL offer to smooth out creases and folds, off unless the page is smoothed already, and SHALL show each look with it before anything
is changed. The bulk actions of the document list SHALL offer each look with and without it.

#### Scenario: Comparing
- **WHEN** the choice is ticked in the dialog
- **THEN** the previews show the page without its creases, and the document is unchanged until it is applied

#### Scenario: Several documents
- **WHEN** two documents are selected and "Grey, smoothed" is chosen
- **THEN** the scanned pages of both are cleaned up without their creases
