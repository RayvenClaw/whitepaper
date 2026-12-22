# Spec Delta

## Purpose
Turning paper into a clean multi-page PDF with the phone camera, entirely on the phone.

## ADDED Requirements

### Requirement: Capturing pages
The app SHALL take pages from the camera and from chosen pictures, in any number, without a connection and without a permission to use the camera at other times. An unfinished scan SHALL survive the app being closed by Android.

#### Scenario: App closed while the camera is open
- **WHEN** Android ends the app while the second page is being photographed
- **THEN** the first and second page are in the scan when the app is back

### Requirement: Edge detection and correction
The app SHALL find the sheet in the photo and flatten its perspective, SHALL use the whole photo when it finds none, and SHALL let the user move each corner.

#### Scenario: Sheet at an angle
- **WHEN** a light sheet is photographed at an angle on a darker table
- **THEN** the page shows only the sheet, as a rectangle

### Requirement: Clean-up and order
Each page SHALL be turnable, movable, replaceable and removable, and SHALL offer colour, grey and black-and-white rendering that evens out shadows, next to the unchanged photo.

#### Scenario: Shadow on the sheet
- **WHEN** black-and-white is chosen for a page half in shadow
- **THEN** the text of both halves is legible on a white background

### Requirement: Saving
Saving SHALL create one PDF of all pages and put it into the upload queue with the chosen title. Text recognition is done by the server. The scan SHALL be kept until that has succeeded.

#### Scenario: Saved offline
- **WHEN** the user saves a three-page scan offline
- **THEN** a three-page PDF is in the queue and the scan is empty again
