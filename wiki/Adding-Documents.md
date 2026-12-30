## What can be added

PDF, JPEG, PNG, TIFF (all pages), WebP, GIF, BMP, plain text, Markdown and CSV.

Office files, e-mails and HEIC photos are not taken in. Save them as PDF or JPEG first.

## In the web UI

* **Drop files** onto any page, or use **Upload → Choose files**. Labels can be chosen before; what every document gets is set under *Settings → New documents*.
* **Upload → Scan with the camera** makes one PDF of several photos. Pages can be turned, cropped, moved and taken again before they are saved.
* **Write** makes [memos and letters](Memos-and-Letters).

## The watched folder

What is put into the folder `consume` is taken in and then removed from there. A file is taken once it stops growing, which is checked every few seconds, so a scanner can
write into it directly.

| You want | Setting (*Settings → Server*, or the variable) |
|---|---|
| subfolders, too | *Look into folders inside it as well* (`PAPERLESS_CONSUMER_RECURSIVE`) |
| the names of the subfolders as tags | *Folders become tags* (`PAPERLESS_CONSUMER_SUBDIRS_AS_TAGS`): a file in `house/tax` gets the tags "house" and "tax" |
| to leave some files alone | `PAPERLESS_CONSUMER_IGNORE_PATTERNS` |

Another place for the folder: `WHITEPAPER_CONSUME_DIR` in `.env`. It has to be writable by uid 1000, or files cannot be removed from it.

A file that could not be read stays there and is not tried again until it changes. **Tasks** says what was wrong.

## From a phone or a script

* The [Android app](Android-App) scans, and takes files that other apps share.
* Apps and scanner tools made for paperless-ngx: give them the address of whitepaper.
* A script sends a file with [one request](REST-API#send-a-document).

## What happens then

1. Pages that have no text are recognised by Tesseract, on your own computer. In a PDF with text and scans only the scans are read. Rotated pages are turned.
2. Pictures and scans become a searchable PDF. **The original file is kept beside it**, and both can be downloaded.
3. The date is taken from the text (German and English dates). If there is none, it is the day the document was added. A birthday is not taken for it: not if the text says that it is one, and not if it says nothing but you have other documents that do, or at least three newer ones with the same date. To correct older documents, use [Fill in what is missing](Labels-and-Automatic-Filing#older-documents).
4. [Labels](Labels-and-Automatic-Filing) are set, and the inbox tag.
5. If a photo shows more than the paper, or the page is crooked, [a cut is proposed](Working-on-Pages#cut-to-fit).

## The same file twice

A file you upload a second time becomes a second document. Imports from paperless-ngx and the upload queue of the Android app take care of this by themselves.
