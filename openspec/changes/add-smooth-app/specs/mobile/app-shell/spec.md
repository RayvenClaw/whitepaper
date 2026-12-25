# Spec Delta

## ADDED Requirements

### Requirement: The screen never waits
The app SHALL read and write its library, its files and the network beside the thread that draws. A setting SHALL count at once, also if it cannot be written yet.

#### Scenario: Tapping while a sync writes
- **WHEN** a sync is writing and the user opens a label, a document and changes a setting
- **THEN** each of them shows at once, and what was changed is written as soon as that is possible

#### Scenario: Large library
- **WHEN** there are 10,000 documents and 200 correspondents on the phone
- **THEN** a tap on a label shows its documents within a tenth of a second

### Requirement: Motion
Pages, sheets, questions and messages SHALL come and go visibly, a deeper page from the right and the one before it from the left. A tap on something that is on its way out SHALL
do nothing. If the phone is set to remove animations, nothing SHALL move.

#### Scenario: Sheet
- **WHEN** the user taps +
- **THEN** the sheet slides in from below while the page behind it is dimmed, up to the edges of the glass, and slides out again when it is closed

#### Scenario: Animations removed
- **WHEN** "Remove animations" is on in the phone's settings
- **THEN** sheets and pages are there with the first picture

### Requirement: Fingers
The app SHALL offer: pushing a document in the inbox to the right to be done with it, with an undo; holding a document in the list to select it; swiping from one document to the
next one of its list; pulling a sheet down to close it; a handle beside long lists that says where in the list it is; and a tap on the chosen tab to get to its top. Each of these
SHALL also be possible with a button, except for the handle and the tap on the tab. None of them SHALL delay scrolling, or be taken for it.

#### Scenario: Pushed aside
- **WHEN** a document in the inbox is pushed far enough to the right, or flicked there
- **THEN** it leaves to that side, the others close the gap, and a message offers to undo it

#### Scenario: Quick thumb
- **WHEN** a thumb flicks the list upwards from its top within 50 ms
- **THEN** the list moves, and no document opens

#### Scenario: Crooked thumb
- **WHEN** the inbox is scrolled with a movement that drifts to the side
- **THEN** it scrolls, and nothing is marked as done

### Requirement: Places are kept
A page SHALL be where it was left when the user comes back to it: the four main pages, the settings, a page of the server's administration below another one, and a document with
the place looked at.

#### Scenario: Back from a page of the settings
- **WHEN** the user opens a page from the lower end of the settings and goes back
- **THEN** the settings are still scrolled to that end

### Requirement: No late jumps
When something begun on one page is finished, the app SHALL NOT leave the page the user has gone to meanwhile.

#### Scenario: Files filed late
- **WHEN** files are being put into the queue and the user opens a memo
- **THEN** the memo stays open

#### Scenario: Saved late
- **WHEN** the user saves something in the administration, does not wait for a slow server, and goes elsewhere
- **THEN** a message says that it was saved, and the user stays where they are

### Requirement: Taps count
A tap SHALL count also while a page is read again. What the user does with a document SHALL concern the one that is open, however quickly it follows on opening it.

#### Scenario: Slow server
- **WHEN** the user goes back to a page of the administration that is being read again, and taps an entry of it
- **THEN** that entry opens at once

#### Scenario: Edited right after opening
- **WHEN** the user opens a document after another one and taps "Edit" before its details were read
- **THEN** its own details are offered for editing, not those of the other one
