# Moving from paperless-ngx

A whole archive can be taken over: files, text, IDs, notes, custom fields, saved views, share links, permissions, users and their passwords.

1. Where paperless-ngx runs: `docker compose exec webserver document_exporter ../export --zip`
2. In whitepaper, as administrator: *Upload* → *Import from paperless-ngx*, and choose the ZIP file. It is sent in parts of 16 MB (so proxies
   with a size limit are fine) and goes on after a lost connection. You see what it contains, then start the import.

Or without the browser, e.g. for a very large archive. It takes the ZIP file or the export directory:

```sh
docker compose run --rm -v /path/to/export:/export:ro whitepaper import /export
```

An import only adds. What is here already stays as it is and is not doubled: accounts, groups and custom fields with the same name, labels with the
same name and owner, documents with the same content. So you can import again later to fetch what is new. IDs are kept unless they are taken, so an
import into an empty archive keeps all of them. If anything fails, nothing is changed. Files are compared with their checksums first; missing or
damaged ones stop the import unless you allow it (`--force`). An uploaded export needs free space for the ZIP file (data volume) and
its files (media volume). Mail rules and workflows are not imported, and nested tags become separate ones. Apps sign in again with the same username and password.

## What is different afterwards

whitepaper answers like paperless-ngx 3.6, so apps and scripts go on working once they have the new address. Where it does differ on purpose:
[compat-exceptions.md](../compat-exceptions.md).

## Going back

`whitepaper export <dir>` writes the same format, for `document_importer` of paperless-ngx 3.6 to read: nobody is locked in.

```sh
docker compose run --rm -v /path/to/empty/folder:/export whitepaper export /export
```

The folder has to be writable by uid 1000.
