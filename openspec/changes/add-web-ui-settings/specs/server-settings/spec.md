# Spec Delta

## ADDED Requirements

### Requirement: Server settings without a restart
Superusers SHALL be able to set through `/api/config/`, and in the web UI, the name of the archive, when text is read (`mode`) and in which
languages, the template for file names, whether the watched folder's subfolders are read and become tags, and after how many days the trash is
emptied. A setting SHALL apply to work that begins after it, without a restart, and go before the environment variable;
`null` SHALL return to the environment variable.

#### Scenario: Another language
- **WHEN** an administrator adds French, which is installed, and a French scan is uploaded
- **THEN** it is read with French, and still after a restart

#### Scenario: Back to the environment
- **WHEN** an administrator takes back the time after which the trash is emptied
- **THEN** `PAPERLESS_EMPTY_TRASH_DELAY` or its default applies again

### Requirement: Only settings that work
A value the server cannot use SHALL be refused with the reason and change nothing, e.g. a language that is not installed. A language
that was removed after it was chosen SHALL NOT keep the server from starting.

#### Scenario: Misspelt mode
- **WHEN** a client sends the mode "sometimes"
- **THEN** the answer is 400 and the mode stays as it was
