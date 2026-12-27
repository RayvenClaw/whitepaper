```sh
docker compose pull && docker compose up -d
```

The database is copied before a new version changes it. Still, have a [backup](Backups-and-Restoring) that is newer than your last documents.

* **What is new** is in the [changelog](https://github.com/RayvenClaw/whitepaper/blob/main/CHANGELOG.md).
* **Which version runs**: *Settings → About*, or `docker compose exec whitepaper whitepaper --version`.
* **Decide yourself when**: put a version such as `v1.2.3` into `WHITEPAPER_TAG` in `.env`. `latest` takes the newest one with every `pull`.
* **The app** is updated by opening the new APK from the [release page](https://github.com/RayvenClaw/whitepaper/releases/latest). Its library stays.

After some updates whitepaper does something once in the background, such as reading texts again with a better method. You can go on working meanwhile; the log says what it does.

## The compose file

A new version may come with a changed `compose.prod.yaml` or new variables in `.env.example`. The changelog says so if you have to do something. To compare:

```sh
curl -fL https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/compose.prod.yaml | diff compose.yaml -
```

## Going back to an older version

An older version may not be able to read a database that a newer one changed. Restore a backup made before the update and set `WHITEPAPER_TAG` to that version.
