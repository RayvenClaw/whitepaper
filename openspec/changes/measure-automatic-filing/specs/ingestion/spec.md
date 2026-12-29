# Spec Delta

## MODIFIED Requirements

### Requirement: Learning each label
Tags, document types and storage paths SHALL be learned from the documents that left the inbox, by their words and their correspondent. How sure it has to be SHALL be tried out on documents that were not
learned from, and weigh what is given wrongly against what is left open. Types and storage paths SHALL be found by the words that give them away, or else by all words together. A type or storage path
that is not to be given by itself SHALL NOT be replaced by another that is less alike. A document type without a rule SHALL be given like one set to `auto`; tags and storage paths without a rule SHALL only
be suggested.

#### Scenario: Small archive
- **WHEN** 300 documents are filed and a new one resembles those of one type
- **THEN** it gets that type

#### Scenario: Cannot be told
- **WHEN** a tag was given without any connection to what the documents say
- **THEN** no document gets it by itself

## ADDED Requirements

### Requirement: Measuring with one's own documents
`whitepaper evaluate` SHALL learn from the older documents outside the inbox, file the newest fifth (at most 1000) without having seen them, and say for correspondents, types, storage paths, tags and dates
how many were right, wrong and not found. It SHALL change nothing and send nothing anywhere.

#### Scenario: Large enough archive
- **WHEN** it runs with 50 documents
- **THEN** it learns from 40 and says how the other 10 were filed

#### Scenario: Too few documents
- **WHEN** there are fewer than 20
- **THEN** it says that there is nothing to measure

### Requirement: Written dates
The server SHALL read dates with dots, slashes and dashes, with names of months in German and English, and with two-digit years if there is no other date. The day comes first, unless that cannot be.

#### Scenario: Receipt
- **WHEN** a receipt says "DATE 15-07-18"
- **THEN** its date is 2018-07-15
