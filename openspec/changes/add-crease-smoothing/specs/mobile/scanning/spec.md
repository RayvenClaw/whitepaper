# Spec Delta

## ADDED Requirements

### Requirement: Creases of scanned pages
Each page of a scan SHALL offer to smooth out its creases, on the phone and without a connection, for each look but the unchanged photo. The choice SHALL be
remembered for the next page, SHALL survive the app being closed, and SHALL have a default in the settings, which is off.

#### Scenario: Crumpled receipt
- **WHEN** creases are smoothed out for a photographed receipt and the scan is saved
- **THEN** the PDF shows it flat, with straight lines and evenly lit

#### Scenario: Unchanged photo
- **WHEN** "Photo" is chosen for a page
- **THEN** the page keeps its creases, and the choice is not offered
