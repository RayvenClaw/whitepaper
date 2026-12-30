# Spec Delta

## MODIFIED Requirements

### Requirement: Learning each label
Tags, document types and storage paths SHALL be learned from the documents that left the inbox, by their words, by pieces of these and by their correspondent. How sure it has to be SHALL be tried out on
documents that were not learned from, and weigh what is given wrongly against what is left open. A type or storage path that is not to be given by itself SHALL NOT be replaced by another that is less
alike. A document type without a rule SHALL be given like one set to `auto`; tags and storage paths without a rule SHALL only be suggested. If a document has no type and none is sure, up to three of the
most likely ones SHALL be suggested, the best first.

#### Scenario: Small archive
- **WHEN** 300 documents are filed and a new one resembles those of one type
- **THEN** it gets that type

#### Scenario: Cannot be told
- **WHEN** a tag was given without any connection to what the documents say
- **THEN** no document gets it by itself

#### Scenario: Not sure
- **WHEN** a document resembles those of two types
- **THEN** it gets none, and its page suggests both

## ADDED Requirements

### Requirement: Birthdays
The server SHALL NOT take a date for that of a document if the text calls it a birthday. An old date about which the text says nothing SHALL NOT be taken either if another document clearly calls it a birthday,
or at least three newer documents have it. *Fill in what is missing* SHALL replace such a date with the one the text gives, or else with the day the document was added.

#### Scenario: Letter from a doctor
- **WHEN** a text says "geb. 12.03.1985" and further down "Wien, 05.02.2024"
- **THEN** its date is 2024-02-05

#### Scenario: Nothing but a birthday
- **WHEN** the birthday is the only date in the text
- **THEN** the document is dated on the day it was added

#### Scenario: Dated wrongly before
- **WHEN** a document has a birthday as its date, and *Fill in what is missing* is used on it
- **THEN** its date is corrected
