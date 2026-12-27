# Spec Delta

## ADDED Requirements

### Requirement: Every scheduled day
A scheduled backup SHALL run once on each of its days in the time zone of the server, also when clocks are put forward or back over its time. The API SHALL tell the server's time and the next backup.

#### Scenario: Clocks put forward
- **WHEN** the backup is set to 2:30 and clocks go from 2:00 to 3:00
- **THEN** it runs at 3:30 summer time

### Requirement: Interrupted backups
A backup that was running when the server stopped SHALL be recorded as failed. A scheduled one SHALL be made up for on the same day, once.

#### Scenario: Restart at night
- **WHEN** the server is restarted while the scheduled backup runs
- **THEN** another one starts after that, and the history shows both

### Requirement: Failures are seen
The menu of the web UI SHALL show administrators that the last backup failed or was incomplete.

#### Scenario: Full disk
- **WHEN** the last backup failed and an administrator opens any page
- **THEN** there is a mark beside *Backup* in the menu
