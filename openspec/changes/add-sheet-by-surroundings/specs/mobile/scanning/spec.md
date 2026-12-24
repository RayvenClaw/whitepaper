# Spec Delta

## ADDED Requirements

### Requirement: The whole sheet is found
The app SHALL find a sheet by what is around it, also if it is folded or bent, and SHALL NOT take one of its panels for the sheet. If it cannot tell the sheet from what it
lies on, or the page fills the picture, it SHALL keep the whole photo.

#### Scenario: Folded letter
- **WHEN** a letter with a dark panel between two folds is photographed
- **THEN** the corners are those of the whole letter

#### Scenario: White table
- **WHEN** white paper lies on a table that is nearly white
- **THEN** it is found

#### Scenario: Page that fills the picture
- **WHEN** a picture is a page with a frame, a table or a tinted box printed on it
- **THEN** nothing is cut off

### Requirement: Photos are taken when the outline is right
The scanner SHALL look at the camera's picture in colour. It SHALL take the photo by itself only if the outline of the sheet is right as well, and SHALL mark a sheet it is less sure of without
taking the photo.

#### Scenario: Calm hand
- **WHEN** the phone is held still over a sheet on a table for a second
- **THEN** the photo is taken with the corners of the sheet

#### Scenario: Things on the sheet
- **WHEN** a pen and a cable lie across the sheet
- **THEN** the sheet is marked, and the photo is taken when the user asks for it
