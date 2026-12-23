# Spec Delta

## MODIFIED Requirements

### Requirement: Capturing pages
The app SHALL take pages from the camera and from chosen pictures, in any number, without a connection. It SHALL ask for the permission to use the camera when the scanner is opened first and use the camera only while it is open. An unfinished scan SHALL survive the app being closed by Android.

#### Scenario: App closed while the camera is open
- **WHEN** Android ends the app after the second page was photographed
- **THEN** the first and second page are in the scan when the app is back

#### Scenario: Camera not allowed
- **WHEN** the user does not allow the camera
- **THEN** the scanner says what it is for and offers to allow it, and pages can still be added from pictures

## ADDED Requirements

### Requirement: Live scanner
While the camera is pointed at paper the app SHALL mark the edges of the page in the camera's picture, and SHALL take the photo by itself once it is at least 90 % sure of the page and the page has been held still. The user SHALL be able to take the photo by hand at any time and to switch off taking it automatically.

#### Scenario: Letter on a table
- **WHEN** a user holds the phone over a letter that lies on a table
- **THEN** its edges are marked, and within about a second of holding still the photo is taken without touching the screen

#### Scenario: Not sure
- **WHEN** the edges are hard to see, or only a table printed on the page is found
- **THEN** no photo is taken by itself, and the button takes one

### Requirement: Page after page
The scanner SHALL go on with the next page until the user is done, and SHALL NOT take the same page twice by itself.

#### Scenario: Three pages
- **WHEN** a user lays three pages one after the other under the phone and then chooses "Done"
- **THEN** the scan has three pages, in this order

#### Scenario: Page stays
- **WHEN** a page is still there after its photo was taken
- **THEN** no second photo is taken, and the scanner says so

### Requirement: Reading a receipt's code
For receipts the scanner SHALL read the QR code from the camera's picture as soon as it can be read.

#### Scenario: Code in sight
- **WHEN** the QR code of a receipt is in front of the camera
- **THEN** the scanner closes and the receipt is processed, without a photo being taken by hand
