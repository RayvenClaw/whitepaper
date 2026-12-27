# Backups

Enable them under **Backup** (administrators) or with environment variables. A backup is a consistent database snapshot plus the
document files.

* **Local**: `tar.zst` archives in `PAPERLESS_BACKUP_DIR` (default `<data>/backups`; mount a separate volume for it). Set a
  passphrase and archives are encrypted (age). Each archive is read back and verified before the run counts as successful.
* **Proxmox Backup Server**: set repository (`user@realm[!token]@host[:port]:datastore`), the server's **certificate fingerprint**
  (copied by you from the PBS dashboard; whitepaper never trusts a certificate automatically), and the password or API-token secret
  (`PAPERLESS_BACKUP_PBS_PASSWORD` or `…_FILE`, or the settings page). Enable *client-side encryption* to create a Proxmox key
  (shown once; **keep a copy**, without it encrypted snapshots cannot be restored) or import an existing one. The PBS user needs the
  `DatastoreBackup` role (plus `Datastore.Prune` if whitepaper should prune).
* **Restore** (offline, into an empty directory):

```sh
whitepaper restore --from whitepaper-backup-….tar.zst[.age] --to /restore
PAPERLESS_BACKUP_PBS_PASSWORD=… whitepaper restore --pbs-snapshot host/whitepaper/2026-12-14T02:30:00Z \
  --repository user@pbs@host:datastore --fingerprint aa:bb:… [--keyfile key.json] --to /restore
PAPERLESS_DATA_DIR=/restore/data PAPERLESS_MEDIA_ROOT=/restore/media whitepaper serve
```

The server's key for [phones](phones.md) is not in backups: after a restore, sign in again with them.
