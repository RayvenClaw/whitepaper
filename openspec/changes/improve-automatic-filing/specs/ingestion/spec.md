# Spec Delta

## ADDED Requirements

### Requirement: Learning each label
Tags, document types and storage paths SHALL be learned from the documents that left the inbox, by their words and their correspondent. A label SHALL only be given by itself if it was mostly right on
documents held back, or, with too few to try that, if it is quite clear. A document type without a rule SHALL be given like one set to `auto`; tags and storage paths without a rule SHALL only be suggested.

#### Scenario: Small archive
- **WHEN** 300 documents are filed and a new one resembles those of one type
- **THEN** it gets that type

#### Scenario: Cannot be told
- **WHEN** a tag was given without any connection to what the documents say
- **THEN** no document gets it by itself

### Requirement: Learning only when needed
The server SHALL NOT learn again when nothing changed that it learns from, and SHALL spend at most a fiftieth of its time on it.

#### Scenario: New title
- **WHEN** only the title of a document is changed
- **THEN** nothing is learned again

### Requirement: The date that is meant
A new document SHALL get the date that the text calls its date, if there is one, and never one that is called a birthday.

#### Scenario: Order and invoice
- **WHEN** a text says "Bestellt 01.02.2024" and then "Rechnungsdatum: 05.02.2024"
- **THEN** the document is dated 2024-02-05

### Requirement: New senders
If no correspondent fits a document without one and its text names a company, the suggestions SHALL have that name for those who may add correspondents, unless there is one of that name.

#### Scenario: First letter
- **WHEN** a user opens the first letter of "Maier Dach GmbH"
- **THEN** one click makes the correspondent and chooses it, in the web UI and in the app

### Requirement: Filling in what is missing
Users SHALL be able to have selected documents filed like new ones. Only labels they can see SHALL be given, and what was chosen SHALL stay.

#### Scenario: Correspondent chosen by hand
- **WHEN** a selected document has a correspondent but no type, and a rule fits for both
- **THEN** it gets the type and keeps its correspondent
