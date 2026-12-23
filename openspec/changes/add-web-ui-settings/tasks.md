# Tasks

## 1. Server
- [x] 1.1 `/api/config/` takes effect without a restart and checks values; verify: unit tests, API test

## 2. Web UI
- [x] 2.1 Settings pages, menu, appearance; verify: unit tests, browser test
- [x] 2.2 Document list with chosen columns, cards and sorting by heading; verify: browser test
- [x] 2.3 Backup and Manage with addresses, page heads, lists on phones; verify: browser tests, layout check of every page at 390, 768, 1024 and 1440 px in both themes
- [x] 2.4 Contrast of at least 4.5:1 for text with every accent colour in both themes; verify: measured in the browser
- [x] 2.5 Backup page against a real Proxmox Backup Server (`scripts/e2e_backup_ui.cjs`)
- [x] 2.6 Large archives: names sorted by the server, tags found by typing, tasks and trash in pages; verify: unit tests, browser test, 35 000 documents with 600 tags and 900 correspondents
