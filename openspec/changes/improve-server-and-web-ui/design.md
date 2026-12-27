# Design

## Indexes that answer by themselves

The text of a document is in its row, so that reading any other column of many rows means going past megabytes of text. Each list, count and sum the pages need is therefore answered by an
index that has all of its columns: the order, `owner_id` for who may see it, and for the statistics the kind of file and `length(content)`. They leave out the trash
(`WHERE deleted_at IS NULL`).

The old index on `deleted_at` is gone. SQLite took it for selective, though almost all documents have the same value there, and preferred it to every better one.
A test (`db.rs`) looks at the query plans, so that a new column in a query does not undo this unnoticed.

With 12 000 documents: a sorted page 17 → 1 ms, the inbox count 6 → 0.02 ms, the statistics 45 → 1.5 ms. Permissions of other users are looked up for each document as before.

## Many documents at once

A bulk edit was a loop with a transaction for each document, and another one for its index entry. Now it is a few statements over a list of ids (`json_each`) in one transaction,
and the index is rebuilt 250 documents at a time, so that others can write in between. If any document may not be changed, or a label does not exist, nothing is.

Moving files to new names cannot be part of a transaction. For more than 50 documents it goes on in the background.

## Thumbnails

`image` writes WebP without loss only. Scanned paper is noise to such a format. libwebp (BSD, through `libwebp-sys`, one small `unsafe` block in `thumbs.rs`) at quality 80 makes 10 KB of 240.

*Alternatives:* the `webp` crate brings a libwebp of 2023 with a known flaw in its decoder; encoders written in Rust are young. JPEG would be twice as large and would not be what
clients expect at that address.

## Files by address

The web UI loaded each picture and PDF with `fetch` and kept them in memory. The session is a cookie, so a plain address works as well: the browser shows a PDF while it loads, loads pictures only when they
come into sight, and keeps them. For that the address carries the time of the document's last change (`?v=`), and the answer may be kept for good. Files are written before that time is, so whoever
sees the new time gets the new file.

## Errors

axum answers a request it cannot read with plain text. `api/extract.rs` has the same extractors with the errors of the API. Only `/api/token/` takes forms: for all other requests a
form could not say whether `3` is a number or a title. `/api/auth/login/` must not take them: a form on another page could sign somebody in.

## The licence in the product

`mobile/notices.py` collects the licence texts from the sources of the crates and npm packages that end up in the program, and from PDFium's archive. It fails if one has none. It runs while the image is
built, so the notices are always those of what is in it. The programs from Debian and Proxmox in the image are works of their own, with their terms in `/usr/share/doc`.
Two tests keep it so: `cargo deny` for crates, `licences.test.ts` for what is sent to browsers.
