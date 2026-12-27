# Proposal

## Why

whitepaper is to be published under the GNU General Public License, version 3. A review of the server and the web UI before that found things that were wrong, slow or
inconvenient: German dates that were never recognised, a backup that was left out on two days of the year, one label renamed in twelve seconds, thumbnails of 200 KB, sign-ins that
paperless-ngx takes and this server refused, and a page that could only be searched from one place.

## What Changes

- **Licence**: GPL-3.0-only. The image, the web UI and `--version` say so, and bring the notices of everything that is in them.
- **Faster**: lists, counts and statistics come from indexes made for them; changes of many documents are one step; thumbnails are a tenth of the size; the web UI is
  compressed when it is built; scans of many pages and the classifier need a fraction of the memory.
- **Safer**: changes of many documents, of permissions and of accounts are made completely or not at all; the last superuser cannot be lost; an empty list is never the whole
  trash; the state of the server is for staff; answers about documents are not kept by browsers and proxies; shared files are kept out of search engines.
- **More compatible**: `POST /api/token/` takes forms; every error is JSON; a changed storage path moves the files of its documents; counts beside labels are of what the user may see.
- **Right**: dates such as "3. März 2024" and "5. Jänner 2025"; no document from the future; long titles; backups on the days clocks change and after a restart; the classifier no longer
  learns from its own guesses in the inbox; umlauts in the preview of text files.
- **Complete**: of TIFF files in black and white, which office scanners make, only the first page was read. Now all are, and documents taken in before are read again. The same goes for scans
  in a PDF that also has a page of text. Text of PDFs keeps its words apart and its tables in lines.
- **Found**: a word finds longer ones that begin with it, and words split at the end of a line are whole.
- **Free to leave**: `whitepaper export` writes what paperless-ngx 3.6.0 can import, with everything in it. Before, that failed. Downloads have names that say what they are.
- **Easier**: a finder for documents, labels, views and pages (Ctrl+K), keyboard shortcuts, *Undo* after deleting, selecting everything a filter finds, a badge when the last backup failed, and
  a page that can be installed.
- **Mobile app**: gets *Undo* after deleting in the change of the app that is made at the same time; selecting everything a filter finds is there already, and so is a page about the licence.
  Shortcuts and installing the page are about a computer's keyboard and the browser itself.

## Not taken over

- Throttling sign-ins by address: behind a reverse proxy all have the same one, and what proxies say about it can be made up.
- An index without a second copy of the text: it would save some disk space, and make every change to the index depend on knowing the old text exactly.

## Capabilities

### Modified Capabilities
- `performance`, `api-compat`, `auth`, `ingestion`, `search`, `backup`, `deployment`, `migration`, `web-ui`

## Impact

- One migration (`0013`), which only replaces indexes. Thumbnails that are there are made smaller once, and PDFs read again, in the background.
- New: `libwebp-sys` (libwebp, for thumbnails), `rustix` (free disk space; it was in the tree already).
- `Dockerfile` needs `LICENSE` and `mobile/notices.py`; its new argument `SOURCE_URL` says where the source of a build is.
