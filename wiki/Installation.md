You need Docker with Compose on a 64-bit Intel or AMD computer.

## Start it

In a new folder:

```sh
curl -fLo compose.yaml https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/compose.prod.yaml
curl -fLo .env https://raw.githubusercontent.com/RayvenClaw/whitepaper/main/.env.example
mkdir consume && sudo chown 1000 consume    # what is put in here is taken in
```

Open `.env` and set at least:

| Variable | What to put there |
|---|---|
| `PAPERLESS_ADMIN_PASSWORD` | the password of the first user, at least 8 characters. Without it nothing starts. |
| `TZ` | your time zone, e.g. `Europe/Vienna`. The backup schedule goes by it. |

Then start it and open `http://localhost:8000`:

```sh
docker compose up -d
```

The first user is `admin`. Name and password are only read on the first start; later you change the password in the web UI or on the
[command line](Command-Line#accounts).

## Where things are kept

| In the container | Volume | What is there |
|---|---|---|
| `/usr/src/paperless/data` | `data` | database, keys, search index |
| `/usr/src/paperless/media` | `media` | your documents |
| `/usr/src/paperless/consume` | the folder `./consume` | [watched folder](Adding-Documents#the-watched-folder) |
| `/backups` | `backups` | local [backups](Backups-and-Restoring) |

`docker compose down` keeps the volumes. **`docker compose down -v` deletes them, with all documents.**

The container runs without root and without any rights, and its file system is read-only except for these places. Folders of your own computer that you put in
place of a volume have to be writable by the user with the number 1000.

## Another port

Set `WHITEPAPER_HTTP_PORT` in `.env`, e.g. to `8080`, and run `docker compose up -d` again.

## ARM computers, such as a Raspberry Pi

There is no ready image for them. Building one from the repository is prepared but not tested, and goes without the client for Proxmox Backup Server:

```sh
git clone https://github.com/RayvenClaw/whitepaper.git && cd whitepaper
docker compose build --build-arg PBS_CLIENT=false && docker compose up -d
```

This uses the repository's own `compose.yaml`. If you set no password, it makes one up: `docker compose logs whitepaper | grep password`.

## Next

* [First steps](First-Steps)
* [Set up a backup](Backups-and-Restoring), before the archive matters
* [HTTPS and access from outside](HTTPS-and-Access-from-Outside), if others than your own network shall reach it
