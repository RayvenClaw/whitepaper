# Changelog

What changed for those who use whitepaper, newest first. Versions are the release tags. The details are in the commit messages.

## 1.5.0 - 2026-12-30

### Added

- If it is not sure of the type of a document, its page suggests up to three, the most likely first.

### Changed

- *Auto* finds more types, tags and storage paths, as it also looks at pieces of words: they are the same in "Rechnung" and "Stromrechnung", and most are left where a scan was misread.
  Measured with [real public documents](docs/development.md#how-well-it-files) against 1.4.0: of 500 filed scans the next ones get the right type in 70 instead of 61 %, and a wrong one in
  10 instead of 12 %. With only 100 news articles filed it is 49 instead of 15 %, but there also more wrong ones, 9 instead of 1 %. Learning takes longer: about 2 seconds with 2000 documents.
- *Fill in what is missing* also corrects the date of a document if it is a birthday.

### Fixed

- A birthday in a letter from a doctor, an insurer or an office was often taken for the date of the document. More ways to write one are recognised now, and what your other documents say about a date counts, too.

## 1.4.1 - 2026-12-30

### Fixed

- A text with two dates and no space between them, such as "01.02.2024-29.02.2024" on a bill, stopped 1.4.0 from taking in that document and all that came after it, until the server had been restarted three times.
  Such documents are read now, and whatever goes wrong with one document no longer holds up the others.

## 1.4.0 - 2026-12-29

### Added

- The correspondent of a new document is found by itself: by its name in the text, also right after you made it, or by what its other documents have in common, such as an address or a
  customer number. That needs no rule; *None* switches it off, and rules still go first. Documents that are here already show it as a suggestion.
- The same goes for document types, from three documents on. Tags and storage paths without a rule are suggested on the page of a document.
- A company nobody has made a correspondent of yet is suggested on the page of a document: one click makes it and chooses it.
- *Fill in what is missing* for selected documents gives them the correspondent, type, storage path and tags that fit. What you chose stays.
- `whitepaper evaluate` measures how well documents are filed by themselves, with your own ones: it learns from the older ones and files the newest as if they had just arrived.

### Changed

- *Auto* is much better at tags, types and storage paths. It tries out for each label how sure it has to be, and gives none it cannot tell; it also looks at who a document is from.
  Measured with [real public documents](docs/development.md#how-well-it-files) instead of made-up ones: of the tags it gives 87 % are right instead of 55 %, and it gives a wrong
  type a third to a half less often, for which it leaves some open that it guessed before.
- Many more ways to write a date are read: `23-06-2018`, `15/07/18`, `05-JAN-2017`, `15 JUN 18`, `12/31/2016`. On scanned receipts the date is now right on all instead of 59 %.
- Text files take less than half the work to take in: their little preview is packed in another way.
- It learns within a minute instead of five after something was filed, and not again when only a title or a note was changed. A large archive no longer keeps it busy all the time.
- The date of a new document is the one called so, such as "Rechnungsdatum", and no longer a birthday or the date of an order that comes before it.
- Taking in a large file needs less memory: the server kept two copies of it, and now one.

### Fixed

- *Auto* gave letters of unknown senders to the correspondent that was least unlike. Now they mostly stay without one.
- Many changes at the same moment, from an app that sends them all at once or from several people, got in each other's way: most of them failed with an error after up to 50
  seconds. Now each waits for its turn, which takes milliseconds.
- A change that was under way when the connection broke off (a closed tab, a phone without a network) could stop halfway: saved, but not found by a search, or with the file
  under its old name.
- If the server was stopped by force at the wrong moment, a document could be taken in twice, or the file of a document that was just being renamed was not found any more.
- Turning, editing or deleting pages while the same document was being renamed or read again could lose one of the two changes.
- From the 10 000th document with the same storage path and title on, the file of another one was overwritten.
- The browser signed people out 14 days after they had signed in, however often they came. Now that happens 14 days after the last visit.
- Saving an account under *Users & groups* undid what somebody else had changed about it meanwhile, in the app, too. And a new account that could not be made as wanted
  was left behind without its permissions, and in the way of the next try.

## 1.3.1 - 2026-12-28

- This is 1.3.0 with an APK. A library in the app was withdrawn by its authors on the day of the release, and its next version takes its place.

## 1.3.0 - 2026-12-28

### Added

- A [wiki](https://github.com/RayvenClaw/whitepaper/wiki) explains step by step how to use and run whitepaper.

### Changed

- `PAPERLESS_EMPTY_TRASH_DELAY` is at least one day, as with paperless-ngx. With `0` what was deleted was gone for good within minutes. If it is not a number, the server
  says so and does not start; before, it silently took 30.
- Several pages of a document are read at the same time, one for each core and up to 4: on four cores a scan with 12 pages took 48 seconds and now takes 13. The server needs more
  memory for that while it reads, up to 520 MB instead of 260 with pages in colour at 300 dpi; with little free memory it reads fewer at once. `PAPERLESS_THREADS_PER_WORKER` sets
  the number, `1` is as before. Text recognition also gives way to those who use the web UI meanwhile.
- The dashboard of superusers says when the last backup failed or is not complete, and the app tells them once. Only the page for backups said so.

### Fixed

- A search that begins with `NOT` found the documents it was meant to leave out, and so did a bulk edit of everything it found. `NOT car` now finds all without "car".
- Filters such as "Title contains" now find "Österreich" for "öster", in the app, too. Only the letters from A to Z were found in small and capitals alike.
- Text and CSV files in the encoding of older Windows programs, or in UTF-16 as Excel writes it, lost their umlauts. *Reprocess* puts right those that are here already.
- A file that was put into the watched folder a second time, with the same name and time, stayed there until the next restart.
- Settings that are yes or no are understood in all the ways paperless-ngx does, such as `TRUE` and `Yes`.
- The container was called unhealthy when `PAPERLESS_BIND_ADDR` was set to one address.
- Saving a document in the web UI undid what was changed on the phone or in another tab since the page was opened. Now only what was changed on the page is saved, and tags
  and custom fields are added and taken away one by one. The same goes for tags, correspondents and the like under *Manage*, as a whole field each.
- What was typed while a document was being saved was lost.
- A double click on a slow connection sent notes, share links and new tags twice.
- An upload that got stuck kept the server from stopping, until Docker killed it. It now ends within 8 seconds.
- A page that Tesseract gets stuck on is given up after 10 minutes and named in the task. It held up all documents after it.
- A backup to a Proxmox Backup Server that hangs is given up after 24 hours. It kept all later backups from starting until the server was restarted.
- The web UI and the app say in plain words when the server does not answer, or a proxy in front of it refuses a large file. It said "Failed to fetch" or "HTTP 413".
- The pages for tasks, backups and the import no longer ask the server for news while nobody sees them.

## 1.0.1 - 2026-12-27

### Added

- The image says where to get the source code of the Debian and Proxmox programs in it: `/usr/share/doc/whitepaper/sources.txt`.
- The notices of others' works, in the web UI, the app and the image, begin with where the source code of those works is, PDFium and Skia included.

## 1.0.0 - 2026-12-27

### Changed

- The project is on GitHub. The image is `ghcr.io/rayvenclaw/whitepaper`, and the APK is on the page of each release.
- The README is short, and what it said in detail is in [`docs/`](docs).

### Fixed

- With `compose.prod.yaml` local backups failed with "Permission denied": the volume for them belonged to root. A volume that is empty is put right by the new image.

## 0.12.0 - 2026-12-27

### Added

- The app has a new look: a floating bar with **+** in its middle, documents by month or as large pages, a start page with search and the latest documents.
- Ctrl+K finds documents, labels, views and pages from anywhere, and shortcuts lead through lists and documents (`?` lists them).
- *Undo* after documents were moved to the trash, one or many. Everything a filter finds can be selected at once.
- `whitepaper export` writes what paperless-ngx 3.6 can import, the trash included.
- The filters of the list can take the place of those of a saved view, and views can be renamed and shared.
- The web UI can be installed like an app.

### Changed

- Server, web UI and app are published under GPL-3.0-only, with the notices of everything that is in them.
- "Rechnung" also finds "Rechnungen", and words split at the end of a line are found as a whole. Phrases in quotes are taken as they are.
- The text of PDFs is read by where the words are, each page for itself: a page with text no longer keeps the scans behind it from being read. PDFs that are here already are read
  again once after the update, unless somebody changed their text.
- Lists, counts, statistics and searches are answered several times faster, and thumbnails take a tenth of the space. Those that are there are made smaller once.
- Changes to many documents are made completely or not at all.
- Rules count more than guesses, and the classifier learns only from documents that left the inbox.
- Downloads are named after the document: "2025-01-02 Power Company Bill.pdf".

### Fixed

- Of black and white TIFF files only the first page was taken in. Documents that lost theirs are read again once.
- An empty list sent to the trash emptied all of it.
- An owner that was no number made a document one that everybody could see. Values of the wrong kind are refused now instead of being taken for none.
- A document renamed while a backup was made had no file in it after a restore.
- Merged PDFs could lose the size, fonts or pictures of their pages, and of deleted pages something could stay in the file.
- More dates are recognised, such as "3. März 2024", and a document is no longer dated to the day it is due.

## 0.11.1 - 2026-12-25

- A page in the app zooms to exactly where it was aimed at. This is 0.11.0 with an APK.

## 0.11.0 - 2026-12-25

- The app no longer waits for its library: with 10 000 documents it starts in a tenth of a second, also in the middle of a sync.
- Pages, sheets and messages move, and there are more gestures: push a document out of the inbox, hold one to select several, swipe to the next, pull sheets down.
- Enlarged pages are as sharp as the screen.
- A tap right after opening a document could edit the one opened before it, and a late answer of the server could close a page just begun.

## 0.10.0 - 2026-12-24

- Sheets are found by what is around them, also folded ones and on white tables.

## 0.9.0 - 2026-12-24

- Crumpled paper becomes flat on request: *Smooth out creases*, on the server and in the app's scanner.

## 0.8.0 - 2026-12-24

- The app can do everything the web UI can: custom fields, page tools, several documents at once, share links, permissions, administration, your account.

## 0.7.0 - 2026-12-24

- *Clean up scan*: white paper, dark writing, no shadows, in colour, grey or black and white, for one document or many.
- App and server speak mutual TLS on the ordinary port, without anything to set up. Phones have to sign in once more to use it.

## 0.6.0 - 2026-12-23

- The app has a scanner of its own that marks the page live and takes the photo by itself.
- Much more of the web UI can be arranged: colours, text size, menu, dashboard, columns, cards. Administrators set text recognition, file names and the trash there, too.
- Names are sorted the way people do, and large archives are easier to use.

## 0.5.0 - 2026-12-23

- A whole paperless-ngx archive can be imported in the web UI, also into one in use.
- Uploads that show more than the paper, or are crooked, get a cut proposed.
- Memos and letters, an address book and an emergency folder. In the app also receipts from QR codes, an app lock, a widget and notifications.
- An optional second port lets in only paired phones.
- The findings of a security audit are fixed. Among them: the trash, bulk changes and other people's views asked for too few rights, and imported HTML and SVG files could run scripts.
- A document can no longer be lost when two get the same file name at once, or when the power fails while it is taken in.

## 0.4.1 - 2026-12-22

- Only the building of the image was changed.

## 0.4.0 - 2026-12-22

- The Android app: offline library, upload queue, scanner, backups.
- The web UI got custom fields, more filters, a review mode for the inbox, PDF tools, share links, permissions and scanning with the phone's camera.
- Those who manage users can no longer make themselves superuser or grant what they do not have.

## 0.1.3 - 2026-12-14

- The version is built into the program.

## 0.1.0 and 0.1.1 - 2026-12-14

- The first releases: the API of paperless-ngx, text recognition with Tesseract, search, import and export, two-factor sign-in, backups to local archives and Proxmox Backup Server.
