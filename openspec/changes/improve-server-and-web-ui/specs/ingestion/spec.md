# Spec Delta

## ADDED Requirements

### Requirement: Dates in documents
The server SHALL recognise dates with the names of months in English and German, including the Austrian "Jänner" and "Feber", and dates with a year of two digits if a text has no others.
Without a given date a document SHALL get the first one in its text that is not in the future. All of them SHALL be offered as suggestions.

#### Scenario: Austrian letter
- **WHEN** a letter says "Wien, am 5. Jänner 2025"
- **THEN** its date is 2025-01-05

#### Scenario: Bill
- **WHEN** a bill says "payable until" a day in two weeks, and after that the day it was written
- **THEN** its date is the day it was written

### Requirement: Names the file system takes
No part of a stored file's path SHALL be longer than 200 bytes.

#### Scenario: Long title
- **WHEN** files are named by title and a title has 128 Cyrillic letters
- **THEN** the document is taken in, with a shorter file name

### Requirement: Learning from checked documents
Automatic matching SHALL learn only from documents without an inbox tag.

#### Scenario: Wrong guess
- **WHEN** the classifier gave 400 new documents a wrong correspondent and nobody has looked at them
- **THEN** its next guesses are not worse for it

### Requirement: All pages of a TIFF file
Every page of a TIFF file SHALL be read, whether it is in black and white, grey or colour. A page that cannot be read SHALL NOT hide the others. Documents of which an earlier version read only
the first page SHALL be read again once.

#### Scenario: Office scanner
- **WHEN** a fax-compressed TIFF with three pages in black and white is uploaded
- **THEN** the document has three pages, and the text of all of them can be searched

### Requirement: Memory for one page
While a scan is taken in, the server SHALL hold the pixels of one page at a time.

#### Scenario: Long scan
- **WHEN** a PDF with 30 scanned pages in colour at 300 dpi is taken in
- **THEN** the server needs less than 300 MB for it, and not more for 100 such pages
