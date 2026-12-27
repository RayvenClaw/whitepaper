# Spec Delta

## ADDED Requirements

### Requirement: Within reach
The way to something new SHALL be in the middle of the bar with the main pages, and what can be done with an open document in a bar below it. When the phone lies on its side, the
bar with the main pages SHALL be at the left edge.

#### Scenario: On its side
- **WHEN** the phone is turned on its side on a main page
- **THEN** the bar is at the left, and the page has the whole height beside it

### Requirement: Ways to see the list
The list of documents SHALL be shown with small previews, without any, or as pages beside each other, and the app SHALL remember which. Documents that have in common what
they are sorted by SHALL lie together below a word that says what it is.

#### Scenario: As pages
- **WHEN** the user taps "Show as pages"
- **THEN** the same documents are beside each other as large first pages, and holding one selects it

#### Scenario: Last one of a month
- **WHEN** the first document of a month leaves the list
- **THEN** the next one of that month has the name of the month above it

### Requirement: Licence in the app
The app SHALL show under "About" that it is free software without warranty, the text of its licence, the notices of the works in it, and where its source code is if the build knows. All but the last SHALL work
without a connection.

#### Scenario: Works of others
- **WHEN** the user opens "Works of others" in a released app
- **THEN** every library in it is listed with its licence text

### Requirement: Undo after deleting
After documents were moved to the trash, the message that says so SHALL offer to take that back, also without a connection. If the deletion is on its way to the server already, the app
SHALL ask the server for the documents. It SHALL say so if they stay in the trash.

#### Scenario: Not sent yet
- **WHEN** a document is moved to the trash without a connection and the user taps "Undo"
- **THEN** it is in the list again, and the server never hears of it

#### Scenario: Sent already
- **WHEN** the server has moved the documents to its trash and the user taps "Undo"
- **THEN** the server takes them out again, and nothing else that is in the trash

### Requirement: Notes of a finished task
The page "Tasks" SHALL show what did not work although a document was taken in, if the server says so.

#### Scenario: Protected PDF
- **WHEN** a PDF was filed whose text cannot be read because of a password
- **THEN** its task is shown as done, with that note below
