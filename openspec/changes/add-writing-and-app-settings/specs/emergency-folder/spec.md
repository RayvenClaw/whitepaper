# Spec Delta

## Purpose
Handing important documents to relatives.

## ADDED Requirements

### Requirement: Emergency folder
The user SHALL choose the documents by a tag, SHALL be able to add words for the relatives, and SHALL get a ZIP file and a page that lists the documents. The app SHALL name documents whose file is missing on the phone.

#### Scenario: File not on the phone
- **WHEN** one of the tagged documents was never downloaded
- **THEN** the page marks it, and the list in the ZIP says that it is not in the folder
