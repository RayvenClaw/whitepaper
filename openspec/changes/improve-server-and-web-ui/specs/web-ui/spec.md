# Spec Delta

## ADDED Requirements

### Requirement: Finding from anywhere
Every page SHALL offer to find documents, labels, saved views and pages by a few letters, with the mouse and by keyboard (Ctrl+K). The last word SHALL count as the beginning of one.

#### Scenario: Correspondent
- **WHEN** somebody presses Ctrl+K, types "munch" and presses Enter on "Stadtwerke München"
- **THEN** the documents of that correspondent are listed

### Requirement: Shortcuts
Keys SHALL lead to the main pages, through a list and its documents, and SHALL save. "?" SHALL list them. Single letters SHALL do nothing while somebody types or a dialog is open, and it SHALL be
possible to switch them off.

#### Scenario: Typing
- **WHEN** the title of a document is being typed and has a "g" and a "d" in it
- **THEN** the page stays

### Requirement: Taking deleting back
After documents were moved to the trash, a message SHALL offer to take that back.

#### Scenario: Wrong documents
- **WHEN** 25 documents were deleted and *Undo* is clicked
- **THEN** all 25 are in the list again

### Requirement: Selecting all that was found
When all documents of a page are selected and there are more, the list SHALL offer to select everything the filter finds.

#### Scenario: Several pages
- **WHEN** a filter finds 200 documents on eight pages and all of them are to get a tag
- **THEN** it takes one step

### Requirement: Files by address
Pictures and files SHALL be loaded by their address. A file that changed SHALL be shown at once.

#### Scenario: Long PDF
- **WHEN** a PDF of 80 MB is opened
- **THEN** its first page is there before all of it is loaded

### Requirement: Installing the page
Browsers that can SHALL be able to install the web UI, with its icon and a window of its own.

#### Scenario: Tablet
- **WHEN** somebody adds the page to the home screen
- **THEN** it opens without the browser's bars

### Requirement: Many uploads
Files SHALL be sent a few at a time, with how many are done, and the browser SHALL ask before the window is closed while some are not sent.

#### Scenario: Two hundred files
- **WHEN** 200 files are dropped on the page
- **THEN** three are sent at a time, and the page says how many of the 200 are done
