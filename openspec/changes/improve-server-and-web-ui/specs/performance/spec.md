# Spec Delta

## ADDED Requirements

### Requirement: Lists do not read the text of documents
Sorted lists, the count of the inbox, filters by tag and the statistics SHALL be answered from indexes that hold all they need. A list that leaves out or cuts short the text SHALL NOT load it.

#### Scenario: Query plan
- **WHEN** documents are listed by date for somebody who sees all of them
- **THEN** SQLite goes through one index and sorts nothing

#### Scenario: 12 000 documents
- **WHEN** the first page of an archive of 12 000 documents is listed on a workstation
- **THEN** the answer takes a few milliseconds

### Requirement: Changes of many documents
Changes to many documents SHALL be made in one transaction, and their entries in the search index in groups.

#### Scenario: Renaming a label
- **WHEN** a type that 2 400 documents have gets another name
- **THEN** all of them are found by the new name when the request is answered, about a second later

### Requirement: Small pictures
Thumbnails SHALL be stored with loss at a quality at which the page looks the same. Those stored without loss by earlier versions SHALL be replaced once, in the background.

#### Scenario: Scan
- **WHEN** a noisy scan of a letter is taken in
- **THEN** its thumbnail is smaller than 30 KB

### Requirement: Web UI from the cache
The files of the web UI SHALL be compressed when they are built, and SHALL carry an entity tag, so that a browser that has them does not get them again.

#### Scenario: Second visit
- **WHEN** a browser asks for the page with the tag it was given
- **THEN** the answer is 304 without a body

### Requirement: Downloads of any size
A ZIP file of documents SHALL be sent while it is written, without holding it in memory, and MAY be larger than 4 GB. A missing file SHALL be reported before anything is sent; a
failure after that SHALL break the download off rather than let it look complete.

#### Scenario: Many large documents
- **WHEN** documents of 6 GB together are downloaded
- **THEN** the ZIP file is complete, and the server's memory does not grow with it

### Requirement: Many changes at once
Changes that arrive at the same moment SHALL wait for each other without holding connections to the database that others need.

#### Scenario: A script that sends all at once
- **WHEN** 40 requests change 40 documents at the same moment
- **THEN** all succeed within a second

### Requirement: Changes come to their end
A request that changes something SHALL be completed also when the connection it came over is gone.

#### Scenario: Closed tab
- **WHEN** the browser closes while a document is being saved
- **THEN** the document is saved and found by its new title
