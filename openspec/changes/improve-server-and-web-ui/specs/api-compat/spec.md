# Spec Delta

## ADDED Requirements

### Requirement: Signing in with a form
`POST /api/token/` SHALL take the username, the password and the code of a second factor as JSON, as a URL-encoded form and as multipart form data.

#### Scenario: Script
- **WHEN** a script sends `curl -d username=… -d password=… …/api/token/`
- **THEN** it gets a token

#### Scenario: Form on another page
- **WHEN** a form is sent to `/api/auth/login/`, which sets a cookie
- **THEN** the server answers 415

### Requirement: Errors are JSON
Every error of the API SHALL be a JSON object, with `detail` where it is about no field, also for requests that cannot be read, wrong methods and addresses with something else in the place of an id.

#### Scenario: Broken JSON
- **WHEN** a request brings text that is not JSON
- **THEN** the answer is 400 with a `detail` that says so

### Requirement: All or nothing
`bulk_edit`, `set_permissions` and changes to an account SHALL either be made completely or not at all. Setting a label or field that does not exist SHALL be answered with 400.

#### Scenario: One document of somebody else
- **WHEN** a user removes a tag from 300 documents and may only see one of them
- **THEN** the answer is 403 and none of the 300 has changed

### Requirement: The whole trash only when asked for
`POST /api/trash/` SHALL be about all documents in the trash only if the request has no `documents`. With an empty list it SHALL do nothing.

#### Scenario: Lost selection
- **WHEN** a client sends `{"action": "empty", "documents": []}`
- **THEN** nothing is deleted

### Requirement: Storage paths move files
When the template of a storage path changes, the files of its documents SHALL be moved to their new places.

#### Scenario: Changed template
- **WHEN** the template of a storage path with documents is changed
- **THEN** their files have the new names, shortly after for many of them

### Requirement: Counts of what one may see
`document_count` of labels and the statistics SHALL count only documents and labels the user may see.

#### Scenario: Shared archive
- **WHEN** a user who sees 10 of the 200 documents with a tag lists the tags
- **THEN** that tag has the count 10

### Requirement: Nothing left behind
Answers of the API SHALL carry `Cache-Control: no-store` unless they are files. A file whose version is in its address (`?v=`) MAY be kept by the browser. Shared files SHALL ask search engines not to list them.

#### Scenario: Signed out on a shared computer
- **WHEN** somebody signs out and another person looks through the browser's cache
- **THEN** there are no lists or texts of documents in it

### Requirement: Names of files
Files SHALL be given away under a name made of the document's date, its correspondent and its title: as a download, in a ZIP file, by share links, and in `archived_file_name`. `original_file_name` SHALL stay the name the file was sent with.

#### Scenario: Photo of a bill
- **WHEN** `IMG_2041.jpg` became the document "Bill May" of "Power Company" of 2 January 2025 and somebody downloads it
- **THEN** the file is called "2025-01-02 Power Company Bill May.pdf"

### Requirement: Slips are said
A request with a value that cannot be taken as it is SHALL be answered with 400 and the name of the field, and SHALL change nothing: saved views with rules, columns or numbers that are none; fields with choices but no
choices; permissions that do not exist; templates of storage paths with unknown variables. What is there already, e.g. from an import, SHALL NOT keep other things about the same object from being changed.

#### Scenario: Mistyped variable
- **WHEN** a storage path with the template `{{ correspondant }}/{{ title }}` is saved
- **THEN** the answer is 400 and lists the variables there are, instead of files that are stored without a correspondent

#### Scenario: Mistyped permission
- **WHEN** a group gets the permission `view_documents`
- **THEN** the answer is 400, instead of a group whose members see nothing

### Requirement: No value is taken for none
A value of the wrong kind SHALL be refused with 400, never read as none, as an empty list or as *no*: none takes away a correspondent, an empty list all tags. Numbers of objects MAY be sent as text, and yes and no as
`true`, `"true"` or 1, and SHALL be understood that way before rights are looked at.

#### Scenario: Number as text
- **WHEN** a client sets the correspondent `"5"` for 20 documents
- **THEN** they have the correspondent 5, and with `"x"` the answer is 400 and they keep the one they have

#### Scenario: Superuser in quotes
- **WHEN** an account that manages users but is no superuser sends `{"is_superuser": "true"}`
- **THEN** the answer is 403

### Requirement: Any input
No request, whatever is in it, SHALL be answered with an error 500.

#### Scenario: Character 0
- **WHEN** somebody searches for a text with the character 0 in it
- **THEN** the answer is a list
