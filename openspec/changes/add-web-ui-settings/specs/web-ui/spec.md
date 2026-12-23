# Spec Delta

## ADDED Requirements

### Requirement: Personal settings
Each account SHALL be able to choose how the web UI looks (accent colour, text size, spacing, corners, page width, format of dates and
times) and what it shows: the entries of the menu and the first page, the parts of the dashboard, the columns of the document list
including custom fields or cards instead, and the layout of a document's page. Where there is an order, it SHALL be changeable.

#### Scenario: Custom field as a column
- **WHEN** a user adds the custom field "Due" to the columns and moves it up
- **THEN** the document list shows it there, and on a phone below the title

#### Scenario: Everything hidden
- **WHEN** a user hides all entries of the menu
- **THEN** the settings can still be reached from it

### Requirement: Keeping personal settings
Choices SHALL apply at once, be kept with the account, and be put back to the beginning with one click. What was added to whitepaper
after a choice was made SHALL show up. A change SHALL NOT undo what another tab or client stored.

#### Scenario: Another computer
- **WHEN** a user picks a blue accent colour and signs in on another computer
- **THEN** the web UI is blue there as well, and on the next visit before anything is drawn

#### Scenario: Two tabs
- **WHEN** a user hides a menu entry in one tab and changes the text size in another one opened before
- **THEN** both are kept

### Requirement: Usable at every size
Pages SHALL NOT be wider than the window from 360 px on, and every action SHALL be reachable without scrolling sideways on a phone.
Controls on one line SHALL be level. Text SHALL have a contrast of at least 4.5:1 with every accent colour in both themes.

#### Scenario: Managing tags on a phone
- **WHEN** a user opens the list of tags on a phone
- **THEN** each tag shows its rule, its number of documents and the buttons to edit and delete it

### Requirement: Addresses of settings and lists
Each page of the settings, each list under "Manage" and each part of the backup page SHALL have an address of its own.

#### Scenario: Link to a page
- **WHEN** an administrator opens `/settings/server`
- **THEN** the settings of the server are shown

### Requirement: Large archives
Names SHALL be sorted without regard to case and accents and with numbers by their value, everywhere alike. A list that does not show
everything SHALL say how many there are and lead to the others. Every tag SHALL be found by typing a part of its name.

#### Scenario: Hundreds of tags
- **WHEN** a user with 600 tags types "osterr" on the page of a document and presses Enter
- **THEN** the tag "Österreich" is chosen, and nothing is saved yet

#### Scenario: Many failed tasks
- **WHEN** 300 uploads have failed
- **THEN** the page of the tasks counts 300, shows them page by page, and dismisses all of them at once

#### Scenario: Whole archive in one answer
- **WHEN** a client asks for all documents of an archive with 35 000
- **THEN** it gets them
