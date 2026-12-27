A whole archive can be taken over: files, text, IDs, notes, custom fields, saved views, share links, permissions, users and their passwords.

## In the web UI

1. Where paperless-ngx runs, make an export:

   ```sh
   docker compose exec webserver document_exporter ../export --zip
   ```
2. In whitepaper, as administrator, open **Upload → Import from paperless-ngx** and choose the ZIP file. It is sent in parts of 16 MB. If the connection is lost, choose
   the same file again and it goes on from there.
3. You see what the export contains. Start the import.

It needs free space for the ZIP file (volume `data`) and for its files (volume `media`).

## On the command line

Better for a very large archive. It takes the ZIP file or the export directory:

```sh
docker compose run --rm -v /path/to/export:/export:ro whitepaper import /export
```

## Good to know

* **An import only adds.** What is here stays and is not doubled: accounts, groups and custom fields with the same name, labels with the same name and owner,
  documents with the same content. So you can import again later to fetch what is new.
* **IDs are kept** unless they are taken. Into an empty archive all of them stay the same.
* **All or nothing**: if anything fails, nothing is changed. Missing or damaged files stop the import unless you allow it (`--force`).
* **Not taken over**: what mail rules and workflows do. Tags inside tags become separate ones.
* **Apps sign in again**, with the same username and password, because paperless-ngx does not export tokens.

## A safe way to switch

1. Install whitepaper beside paperless-ngx, on another port.
2. Import, and look around: search for things you know, open a few documents, compare the numbers on the dashboard.
3. Point one app or scanner at the new address.
4. When all is well, stop taking in documents with paperless-ngx, import once more to fetch the last ones, and move the other apps.
5. Keep the old export until the [backup](Backups-and-Restoring) of whitepaper has run and was verified.

## What is different afterwards

whitepaper answers like paperless-ngx 3.6. Where it differs on purpose is listed in [compat-exceptions.md](https://github.com/RayvenClaw/whitepaper/blob/main/compat-exceptions.md). An app that works with
paperless-ngx and not with whitepaper is a bug unless it is in that list; [please report it](https://github.com/RayvenClaw/whitepaper/issues).

## Going back

`whitepaper export` writes the same format, for `document_importer` of paperless-ngx 3.6 to read. The folder has to be empty and writable by uid 1000:

```sh
docker compose run --rm -v /path/to/empty/folder:/export whitepaper export /export
```

At the end it says how many accounts need a new password in paperless-ngx, because their passwords are stored in a way it cannot check.
