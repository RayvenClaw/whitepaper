# Tasks

- [x] 1.1 Dates in German and Austrian, two-digit years, none from the future; verify: unit tests
- [x] 1.2 Names that fit the file system; verify: unit test
- [x] 1.3 Classifier learns from checked documents only, in little memory; verify: unit test
- [x] 1.4 All pages of TIFF files; verify: unit tests, files as office scanners make them, documents taken in before
- [x] 1.5 One page in memory at a time; verify: highest memory with 30 pages in colour, 1647 MB before and 213 MB after
- [x] 2.1 Bulk edits, trash, permissions and accounts in one transaction; verify: API tests with 300 documents and one that may not be changed
- [x] 2.2 Migration 0013; verify: query plans in a test, an older database updated in a test, benchmark with 12 000 documents
- [x] 2.3 Search: labels of choices, words on later lines, ss and ß; verify: API test
- [x] 2.4 ZIP downloads while they are read, ZIP64; verify: unit test with offsets beyond 4 GB and 66 000 entries
- [x] 2.5 Thumbnails with loss, old ones made smaller; verify: unit tests, sizes of eleven documents before and after
- [x] 3.1 Errors as JSON, forms at `/api/token/`, caching rules; verify: API tests
- [x] 3.2 Guards for the last superuser, usernames, the status page and suggestions; verify: API tests
- [x] 3.3 Backups on the days clocks change and after a restart; verify: unit tests
- [x] 4.1 Finder, shortcuts, undo, selecting everything; verify: browser test
- [x] 4.2 Files by address, compressed when built; verify: unit test, browser test
- [x] 4.3 Installable, About; verify: browser test
- [x] 5.1 Licence and notices in the image and the web UI; verify: smoke test, `cargo deny`, `licences.test.ts`
