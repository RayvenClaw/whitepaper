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

### Requirement: Preview on phones
Browsers that cannot show a PDF inside a page SHALL show its pages as pictures, one below the other, which open the PDF when touched. `GET /api/documents/{id}/page/{n}/` SHALL give such a picture to those who may see the document.

#### Scenario: Phone without the app
- **WHEN** a PDF with three pages is opened on an iPhone
- **THEN** all three can be scrolled through and read

### Requirement: Drafts are private
What was written but not saved SHALL stay in the browser for the account that wrote it only. Signing out SHALL delete it, after asking if there is any.

#### Scenario: Shared computer
- **WHEN** somebody begins a letter and signs out, and another person signs in
- **THEN** the other one finds no letter

### Requirement: Encryption without a slip
A new passphrase for backups SHALL have to be entered twice, and the page SHALL say that nobody can open them without it.

#### Scenario: Slip of a finger
- **WHEN** the two are not the same
- **THEN** nothing is saved, and the page says why

### Requirement: Downloads of any size
Backups SHALL be saved by the browser while they arrive, and a download that was broken off SHALL be able to go on.

#### Scenario: Large backup
- **WHEN** a backup of 30 GB is downloaded with a computer that has 8 GB of memory
- **THEN** it is saved

### Requirement: Views that can be changed
The filters and the order the list has now SHALL be able to take the place of those of a saved view, and views SHALL be able to get another name, in the web UI and in the app.

#### Scenario: Narrowed down
- **WHEN** somebody opens a view, adds a tag to the filter and chooses *Save view*
- **THEN** the page offers to change that view, and after that the menu still has it once

### Requirement: Changes of others stay
Saving a document SHALL change only what was changed on the page. Tags and custom fields SHALL be added and taken away one by one.

#### Scenario: Phone and computer
- **WHEN** a document is open in the browser, gets a tag on the phone, and then another title in the browser
- **THEN** it has both the tag and the title

### Requirement: Forms are sent once
A form that is on its way SHALL NOT be sent a second time.

#### Scenario: Double click
- **WHEN** somebody clicks *Add* twice under a note
- **THEN** the document has the note once

### Requirement: Plain words without a connection
The web UI and the app SHALL say in plain words when the server cannot be reached, does not answer, or a proxy refuses a file as too large.

#### Scenario: Lost connection
- **WHEN** somebody saves a document without a connection
- **THEN** the page says that there is no connection to the server, and keeps what was entered
