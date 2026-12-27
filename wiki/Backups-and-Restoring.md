A backup is a consistent copy of the database plus the files of your documents. It is made while whitepaper runs.

> [!IMPORTANT]
> A backup on the same disk does not help when the disk fails. Copy it to another computer, or use a Proxmox Backup Server.

## Local archives

1. Open **Backup → Settings**, choose the days and the time, and turn on *Write archives to a directory*.
2. Set a **passphrase** if the archives leave this computer. They are then encrypted (age). **Nobody can open them without it**, so keep a copy outside the server.
3. Choose how many of the newest are kept, and save.
4. **Back up now** makes the first. Each archive is read back and checked before the run counts as successful.

The archives are in the volume `backups` (`/backups` in the container). To have them in a folder of your own computer, put it in place of the volume in
`compose.yaml`, writable by uid 1000:

```yaml
      - /mnt/nas/whitepaper:/backups
```

The schedule goes by the server's clock: set `TZ` in `.env`.

## Proxmox Backup Server

Under **Backup → Settings** you need

* the repository, `user@realm[!token]@host[:port]:datastore`,
* the certificate's fingerprint, copied from the dashboard of Proxmox Backup Server (*Show Fingerprint*),
* the password or the secret of the API token.

The user needs the role `DatastoreBackup`, and `Datastore.Prune` if whitepaper shall remove old snapshots. **Test connection** says whether it works.

With *client-side encryption* data is encrypted before it leaves the server. The key is shown once: **without a copy of it the snapshots cannot be restored.**

## Restore a local archive

Restoring is done while whitepaper is off, into an empty folder, so it never overwrites what is there.

```sh
docker compose down                                   # without -v !
mkdir restored && sudo chown 1000 restored
docker compose run --rm --entrypoint ls whitepaper /backups      # the names of the archives
docker compose run --rm -v ./restored:/restore whitepaper \
  restore --from /backups/whitepaper-backup-….tar.zst.age --to /restore
```

For an encrypted archive the passphrase is read from `PAPERLESS_BACKUP_PASSPHRASE` in `.env`, or from a file with `--passphrase-file`.

Then let whitepaper use the restored folders. Put this into `compose.override.yaml` beside `compose.yaml`, and run `docker compose up -d`:

```yaml
services:
  whitepaper:
    volumes:
      - ./restored/data:/usr/src/paperless/data
      - ./restored/media:/usr/src/paperless/media
```

The old volumes are still there until you delete them.

## Restore from Proxmox Backup Server

As above, with the snapshot in place of the archive:

```sh
docker compose run --rm -e PAPERLESS_BACKUP_PBS_PASSWORD=… -v ./restored:/restore whitepaper \
  restore --pbs-snapshot host/whitepaper/2026-12-14T02:30:00Z \
  --repository user@pbs@host:datastore --fingerprint aa:bb:… --to /restore
```

If the snapshot is encrypted, put your key into the folder `restored` and add `--keyfile /restore/key.json`.

## Afterwards

* The server's key for phones is not in backups. Sign in again with the app.
* Secrets of the backup itself, set in the web UI, have to be entered again.

## Try it

A backup you never restored is a hope. Do the first two steps above once, on another computer if you can, and look whether your documents are there. **Verify** beside an archive checks it
without restoring; on the command line that is `whitepaper backup verify <file>`.
