# Spec Delta

## ADDED Requirements

### Requirement: The way back
What `whitepaper export` writes SHALL be read by `document_importer` of the version of paperless-ngx this server is compatible with, completely: documents with their files, also those in the trash; labels; custom fields of every type;
notes, share links and saved views; users, groups and permissions. This takes the place of the best effort promised before.

#### Scenario: Back to paperless-ngx
- **WHEN** an archive is exported and the export imported into an empty paperless-ngx 3.6.0
- **THEN** its API gives the same documents, values, notes, files and permissions
- **AND** the command has said that passwords have to be set anew there

### Requirement: Exports with gaps
A document whose file is missing SHALL NOT keep the others from being exported; the command SHALL name it and fail at the end. An export that was broken off SHALL NOT look like a complete one.

#### Scenario: Lost file
- **WHEN** the file of one of 1000 documents is missing
- **THEN** the other 999 are exported, and the command ends with an error that names the one

### Requirement: Views where they were
After an import the saved views on the start page and in the menu of a new user SHALL be the ones that were there before, also if they got other numbers.

#### Scenario: Into an archive with views
- **WHEN** an export with view 6 is imported where another view has the number 6
- **THEN** the start page of the imported user shows the imported view
