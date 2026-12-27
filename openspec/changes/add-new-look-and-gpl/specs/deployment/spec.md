# Spec Delta

## ADDED Requirements

### Requirement: Only what goes with the GPL
Server, web UI and app SHALL be published under GPL-3.0-only. The gates SHALL fail for a crate whose licence is not known to be compatible with it.

#### Scenario: New crate under another licence
- **WHEN** a dependency is added that is only under a licence not on the list
- **THEN** `cargo deny check` fails

### Requirement: Notices
Building the app SHALL collect the licence texts of everything in it, and SHALL fail if one is missing.

#### Scenario: Crate without a licence text
- **WHEN** a crate has no licence file and its licence has no text that could stand in
- **THEN** the build names it and stops
