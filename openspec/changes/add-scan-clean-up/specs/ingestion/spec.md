# Spec Delta

## ADDED Requirements

### Requirement: Scanned pages are cleaned up on request
For pages that are pictures, `POST /api/documents/{id}/looks/` with `look` `color`, `gray` or `bw` SHALL make the archive version, its text and
the thumbnail anew with the light evened out, the paper white and the writing dark; `original` SHALL undo it. Without `pages` it SHALL apply to all
pages that are pictures. The server SHALL NOT clean up or propose it unasked, SHALL keep the original file, SHALL leave pages of text alone, and
SHALL keep cuts and looks independent of each other. Looks follow their pages when pages are deleted and are part of `export` and `import`.
The `bulk_edit` method `clean_up` SHALL do the same for several documents and leave out those without scanned pages.

#### Scenario: Photo with a shadow
- **WHEN** a photo of a letter, half of it in shadow, is cleaned up in black and white
- **THEN** the archive version shows black writing on white paper everywhere, and its text is recognised from the cleaned page

#### Scenario: Mixed PDF
- **WHEN** a PDF has a page of text and two scanned pages
- **THEN** only the scanned pages change, and the text of the other stays selectable

#### Scenario: Undo
- **WHEN** `original` is chosen
- **THEN** the archive version shows the page as it was sent

#### Scenario: Upload
- **WHEN** a badly lit photo is uploaded
- **THEN** it is stored as it was sent, without a proposal to clean it up
