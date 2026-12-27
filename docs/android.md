# The Android app

[`mobile/`](../mobile) is a native app in Rust (no web view). Every release has a signed APK: download `whitepaper-v….apk` from the
[release page](https://github.com/RayvenClaw/whitepaper/releases) on the phone and open it (Android 9 or newer, 64-bit ARM). It keeps working without a connection:

* **At a glance**: four tabs. *Home* has a search field, the inbox and the number of documents, one tap to a scan, a memo or anything else new, your
  saved views and document types with counts, and the latest documents as pages; *Documents* the list with search, views, filters and sorting, month by
  month, with small previews, without any, or as large pages beside each other; *Labels* all tags, correspondents and types; *Inbox* what still has
  to be checked, ticked off one by one, with an undo. **+** in the middle of the bar scans or adds files from everywhere, pulling a page down syncs, and holding the app's icon offers scan, add and search.
* **Quick**: lists, labels and search are there at once, also with ten thousand documents and in the middle of a sync. Push a document in the inbox to the
  right when you are done with it, hold one in the list to select several, swipe to get from one document to the next. Enlarged pages are as sharp as the
  screen. A handle at the edge leads anywhere in a long list; a tap on the tab you are on leads back to its top.
* **Library**: details, text, thumbnails and files of your documents are on the phone; search, filters, reading, editing (title,
  date, correspondent, type, tags, notes, trash) and your saved views work offline and are synced later. New tags, correspondents and
  types can be created while there is a connection. Files are downloaded over Wi-Fi unless you allow
  mobile data; keep all of them or only those you open or mark.
* **Uploads**: chosen files, files shared from other apps and scans wait in a queue and are sent as soon as there is a connection,
  also when the app is closed or the phone was restarted. A file is never uploaded twice.
* **Scanning**: point the camera at a page: its edges are marked while you move, and once the app is 90 % sure and the page lies still it takes the photo by
  itself. Lay down the next page and go on; the same one is not taken twice. A button takes photos by hand, *Auto* can be switched off, and there is a light. Pages are
  straightened, shadows removed, creases and folds smoothed out if you like, and all become one PDF; title, date, correspondent, type and tags can be set right there. All on the phone; the server recognises the text after the upload.
* **Writing**: memos and letters, also without a connection; receipts from the QR code on the till (fetched from the shop, or read from an Austrian register code).
* **Your phone**: app lock with finger, face or PIN, no screenshots, documents in the system's file picker, a widget, notifications about new documents and
  deadlines (the phone asks your server itself every few hours; no push service), several servers, own HTTP headers.
* **Your server**: its tasks, its trash and all of its administration, in the app.
* **Backup**: one file with everything on the phone, optionally encrypted, by hand or daily/weekly into a folder. Restore it in the
  app, without any server, or on a new server with `whitepaper import`.
* **Safety**: if the server suddenly lacks most documents (e.g. it was set up anew), the phone keeps its copy and asks.
  On a phone without any free space the documents stay readable. A certificate the phone does not know is used only after you compared its fingerprint.

* **Mutual TLS**: app and server know each other's keys, and only they can read what goes between them, also over plain `http://` or through a
  reverse proxy. There is nothing to set up ([more](phones.md#mutual-tls-between-app-and-server)).
* **Without a VPN**: if you like, phones use a port of their own that lets in nobody else ([more](phones.md#phones-without-a-vpn)).

* **Everything the web page can do**: labels with their matching rules, custom fields, saved views, share links, permissions; several documents at once;
  turning, deleting, splitting, merging, cutting and cleaning up pages; users and groups, the server's backup, its settings and state, the import from
  paperless-ngx; your password, two-factor code, browsers and phones. These need a connection; editing and labelling do not.

That the app keeps up with the web page is a rule of this project, and `npm test` in `frontend` checks it ([`openspec/project.md`](../openspec/project.md)).

Known limits: the app has no screen reader (TalkBack) support, because its UI toolkit has none on Android yet; background work runs
when Android allows it, which some manufacturers delay. Settings that are about the browser's window itself, such as the width of the page, are in the web page only.
