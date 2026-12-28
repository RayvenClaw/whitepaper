# Spec Delta

## ADDED Requirements

### Requirement: Free software
whitepaper SHALL be published under GPL-3.0-only. Everything that is part of it SHALL be under licences that allow this, checked with every release.

#### Scenario: Unsuitable dependency
- **WHEN** a crate or a package for the web UI comes under a licence that does not go with it
- **THEN** the checks fail

### Requirement: Licence and notices come along
The image SHALL contain the licence and the notices of all works in the program, made when it is built from what is in it. The web UI SHALL offer both to everybody who uses it, with the
address of the source code if the build was told. `whitepaper --version` SHALL name the licence and that there is no warranty.

#### Scenario: Image
- **WHEN** a released image is started
- **THEN** `/licence.txt` and `/notices.txt` have the texts, and *Settings → About* leads to them and to the source of that release

#### Scenario: Missing text
- **WHEN** a crate has no licence text that could be shown
- **THEN** the image is not built

### Requirement: Settings that cannot do harm by a slip
The trash SHALL keep documents for at least one day. A number of days that is none SHALL stop the start with a message. Yes and no SHALL be understood in all the ways paperless-ngx does.

#### Scenario: No days
- **WHEN** `PAPERLESS_EMPTY_TRASH_DELAY` is `0`
- **THEN** a deleted document can be taken back for a day

### Requirement: Health of a server with one address
The health check SHALL ask at the address the server listens on.

#### Scenario: One address
- **WHEN** `PAPERLESS_BIND_ADDR` is one address of the computer
- **THEN** the health check succeeds

### Requirement: An end in time
A server that is told to stop SHALL end within 8 seconds, whatever its connections and tasks do. Tasks that were cut off SHALL begin anew at the next start.

#### Scenario: Stuck upload
- **WHEN** an upload stands still and the container is stopped
- **THEN** the server ends by itself before Docker kills it
