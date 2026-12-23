# Spec Delta

## Purpose
Writing memos and letters that are filed as documents.

## ADDED Requirements

### Requirement: Memos
The user SHALL be able to write a text with a title, headings, lists, boxes to tick and bold words, and to file it as a PDF. The app SHALL do so without a connection.

#### Scenario: Written offline
- **WHEN** a memo is saved in the app without a connection
- **THEN** its PDF waits in the upload queue

### Requirement: Letters
A letter SHALL place the recipient where the window of a DIN long envelope shows it, and SHALL refuse a recipient that does not fit there.

#### Scenario: Too many lines
- **WHEN** the recipient has eight lines
- **THEN** the letter is not made and the user is told why

### Requirement: Nothing written is lost
A draft SHALL survive leaving the page and closing the app, and SHALL be removed only after it was filed or discarded. Characters the PDF cannot show SHALL be named before it is saved.

#### Scenario: Emoji in a memo
- **WHEN** the text contains an emoji
- **THEN** the page says that this character cannot be printed

### Requirement: Import of notes
Markdown, text files and notes of a Google Keep export SHALL be filed as memos; notes in Keep's trash SHALL be left out.

#### Scenario: Shopping list from Keep
- **WHEN** a Keep note with ticked and open entries is imported
- **THEN** the memo shows ticked and empty boxes and has the note's date
