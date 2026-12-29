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

### Requirement: Memory for the pages being read
While a scan is taken in, the server SHALL hold the pixels of those pages only that are being read: one for each core, at most four, and fewer when little memory is free. `PAPERLESS_THREADS_PER_WORKER` SHALL set another number.

#### Scenario: Long scan
- **WHEN** a PDF with 30 scanned pages in colour at 300 dpi is taken in, one page at a time
- **THEN** the server needs less than 300 MB for it, and hardly more for 100 such pages

#### Scenario: Four cores
- **WHEN** the same PDF is taken in on four cores with enough free memory
- **THEN** four pages are read at the same time, and the text is the same and in the same order

### Requirement: Text of PDFs as people read it
The text of a PDF SHALL be read by where its words are on the page: words stay apart and rows of a table stay in one line, whether the page is turned or cropped. Without the library that does this, the words SHALL be read as
they come. PDFs an earlier version read SHALL be read again once, except those whose text somebody has changed.

#### Scenario: Bill with a table
- **WHEN** a PDF says "Grundpreis", "12" and "118,80 €" in three columns of a row
- **THEN** the text of the document has them in one line

#### Scenario: Form
- **WHEN** somebody filled in the fields of a PDF form, or put text on a page with a PDF program
- **THEN** the document is found by what was filled in, except what cannot be seen, such as passwords

#### Scenario: Corrected text
- **WHEN** somebody corrected the text of a PDF before the update
- **THEN** the corrected text stays

### Requirement: Each page of a PDF for itself
Whether a page is read by OCR SHALL be decided for each page: `skip` reads pages without text, `redo` also those whose text cannot be seen (which another program recognised), `force` all of them. A page that is neither cut nor cleaned
up SHALL stay as it is in the archive version, with the recognised text over it.

#### Scenario: Letter with scans
- **WHEN** a PDF has a page of text and behind it two scans
- **THEN** the text of all three pages can be searched, the first page is still text and the scans have the very same pictures

#### Scenario: Password
- **WHEN** a PDF cannot be opened without a password
- **THEN** it is stored, and its task says why it has no text

### Requirement: Recognised text in every language
The text over a scan SHALL have all characters that were recognised, spaces between the words, and each word exactly in its place, so that programs find, mark and copy it, and a part split off or merged with others keeps it.

#### Scenario: Split
- **WHEN** a page with "Rechnung Nr. 2025" is split off a scan
- **THEN** the new document has the text "Rechnung Nr. 2025"

#### Scenario: Polish letter
- **WHEN** a scan says "Zażółć gęślą jaźń" and Polish is installed for OCR
- **THEN** its archive version can be searched for that

### Requirement: Rules before guesses
If the rules of several correspondents match a new document it SHALL get the first of them by name; the same goes for document types and storage paths. A guess of the classifier SHALL count only where no rule matches.

#### Scenario: Two rules
- **WHEN** a letter mentions both "Acme" and "Stadtwerke", and each is the rule of a correspondent
- **THEN** its correspondent is "Acme"

### Requirement: Pages stay what they are
When pages are merged, split, put in order, turned or deleted, each SHALL keep its size, the way it is turned, its fonts and pictures and what was filled in, also where the file says that for several pages together. Of deleted
pages nothing SHALL stay in the file. A page SHALL be able to come twice.

#### Scenario: Files from a Mac
- **WHEN** a PDF whose pages have their size in common, in A4, is merged with another one in A5
- **THEN** the pages of the first are A4 and those of the second A5

#### Scenario: Bookmark
- **WHEN** a page is deleted that a bookmark leads to
- **THEN** its text is not in the file any more

### Requirement: Originals until their successors are there
Documents that are to be deleted after merging or splitting SHALL go to the trash when everything that was made of them has been taken in, and stay if something of it was not. The original of a picture SHALL NOT be replaced by a PDF.

#### Scenario: Full disk
- **WHEN** a document is split in two with its original to be deleted, and one of the two cannot be stored
- **THEN** the original is still there

### Requirement: Text files of older programs
Text files that are not UTF-8 SHALL be read as UTF-16 if they begin with its mark, else as Windows-1252.

#### Scenario: Export of a bank
- **WHEN** a CSV file in Windows-1252 with the word "Grüße" is taken in
- **THEN** a search for "Grüße" finds it

### Requirement: The same file again
A file that comes into the watched folder again after it was taken in SHALL be looked at again, also if its name and time are the same.

#### Scenario: Copied twice
- **WHEN** a file was taken in and is copied into the folder once more with its time
- **THEN** it is taken in without a restart

### Requirement: One page cannot hold up the others
A page that takes Tesseract longer than 10 minutes SHALL be given up and named in the task.

#### Scenario: Stuck page
- **WHEN** Tesseract does not come to an end with a page
- **THEN** the document is taken in without the text of that page, and the documents after it get their turn

### Requirement: A crash loses and doubles nothing
However the server ends, after the next start every document that was sent SHALL be there once, and every document SHALL have its files. While a file gets another name it SHALL be there
under both until the database knows the new one, where the file system can do that. A name that a file has SHALL NOT be given to another.

#### Scenario: Stopped between the document and its task
- **WHEN** the server is killed after a document was stored and before its task is marked as done
- **THEN** the next start marks the task as done, and the document is there once and can be found

#### Scenario: Ten thousand of one name
- **WHEN** a document gets the same storage path and title as 10 000 others
- **THEN** its file gets a name of its own

### Requirement: One change to the pages at a time
Changes to the pages of a document SHALL take place one after the other, and text that was read from pages which changed meanwhile SHALL NOT be kept.

#### Scenario: Turned twice
- **WHEN** two requests turn the same page by 90 degrees at the same moment
- **THEN** it is turned by 180 degrees
