# Spec Delta

## ADDED Requirements

### Requirement: Documents are there at once
Opening a document SHALL show the picture of its first page that the lists have, until the page itself is drawn or has arrived.

#### Scenario: File not on the phone yet
- **WHEN** the user opens a document whose file has to be fetched
- **THEN** its first page is shown as the list knows it, with a line that says that something is on its way

### Requirement: Sharp when looked at closely
Enlarged pages SHALL be drawn anew for the part that is on the screen, as sharply as the screen can show it. The memory this takes SHALL depend on the size of the screen, not on how much they are enlarged.

#### Scenario: Small print
- **WHEN** a page is enlarged six times
- **THEN** the letters have sharp edges a moment later

### Requirement: Pictures of what is on the screen first
While a list is scrolled the app SHALL draw the pictures of the first pages that are on the screen before those that were scrolled past.

#### Scenario: Thrown list
- **WHEN** the list stops after hundreds of documents
- **THEN** the pictures of those on the screen come first
