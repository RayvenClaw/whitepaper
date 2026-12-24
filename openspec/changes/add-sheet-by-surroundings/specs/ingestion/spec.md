# Spec Delta

## ADDED Requirements

### Requirement: Cuts are proposed for whole sheets
The server SHALL find the sheet in a picture the way the app does. It SHALL NOT propose to cut a picture to one panel of a folded sheet, nor to something printed on a page that fills it, and
SHALL NOT propose a cut that leaves out recognised words.

#### Scenario: Photo of a folded sheet
- **WHEN** a photo of a sheet folded in three on a table is uploaded
- **THEN** the proposed cut has all three panels

#### Scenario: Words outside
- **WHEN** words are recognised beside what looks like a sheet
- **THEN** no cut is proposed
