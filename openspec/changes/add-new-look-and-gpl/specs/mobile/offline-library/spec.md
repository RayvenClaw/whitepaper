# Spec Delta

## ADDED Requirements

### Requirement: No sync is lost
A sync that is asked for while something else has the library to itself SHALL take place after that. A background job SHALL NOT stop a sync while the app is in front, and SHALL
take the library for itself only if a backup is due.

#### Scenario: Undo right after the job
- **WHEN** a document's deletion was sent by a background job and the user taps "Undo" while that job is ending
- **THEN** the document is brought back on the server and is on the phone again a moment later
