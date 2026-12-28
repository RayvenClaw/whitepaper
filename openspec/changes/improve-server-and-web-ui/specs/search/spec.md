# Spec Delta

## ADDED Requirements

### Requirement: Words as people write them
A search with "ss" SHALL also find "ß" and the other way round. Custom fields with choices SHALL be found by the label of the choice, and texts of several lines by the words on each.

#### Scenario: Street
- **WHEN** somebody searches for "Hauptstrasse"
- **THEN** documents with "Hauptstraße" are found

### Requirement: Words as people search for them
A word of three letters or more SHALL also find words that begin with it, and documents with the very word SHALL come first when sorted by relevance. Phrases in quotes, numbers and words after `NOT` SHALL be looked for as they are.

#### Scenario: Plural
- **WHEN** a letter says "Alle Rechnungen sind bezahlt" and somebody searches for "rechnung"
- **THEN** the letter is found, after those that say "Rechnung"

#### Scenario: In quotes
- **WHEN** somebody searches for "rechnung" with quotes
- **THEN** the letter is not found

### Requirement: Words split at the end of a line
A word that is split at the end of a line SHALL be found as a whole. Documents an earlier version indexed SHALL be found that way, too, after the update.

#### Scenario: Long word
- **WHEN** a letter has "Jahresab-" at the end of a line and "rechnung" at the start of the next
- **THEN** a search for "Jahresabrechnung" finds it

### Requirement: Choices that change
When a choice of a custom field is renamed or removed, or a field deleted, documents SHALL be found by what they have now only.

#### Scenario: Renamed choice
- **WHEN** the choice "Red" is renamed "Crimson"
- **THEN** documents that have it are found by "Crimson" and no longer by "Red"

### Requirement: Searches that only leave out
What follows `NOT` SHALL never be what is found, also if nothing stands before it. A bulk edit of everything a search finds SHALL go by the same rule.

#### Scenario: NOT at the beginning
- **WHEN** somebody searches for "NOT car"
- **THEN** all documents without "car" are found, and none with it

### Requirement: Filters for every letter
Filters that look for a part of a text SHALL take small and capital letters for the same in every alphabet, on the server and in the app.

#### Scenario: Umlauts
- **WHEN** a filter asks for titles that contain "öster"
- **THEN** "Österreich" is found
