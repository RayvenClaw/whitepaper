Commands run in the container, beside the server:

```sh
docker compose exec whitepaper whitepaper <command>
```

`--help` explains each, e.g. `whitepaper backup --help`.

## Accounts

Useful when nobody can sign in any more.

| Command | What it does |
|---|---|
| `user create <name>` | makes a superuser |
| `user passwd <name>` | sets a password, and ends the user's API tokens |
| `user reset-mfa <name>` | turns off two-factor sign-in |

The password is given with the variable `WHITEPAPER_PASSWORD`:

```sh
docker compose exec -e WHITEPAPER_PASSWORD='a new password' whitepaper whitepaper user passwd admin
```

## Documents

| Command | What it does |
|---|---|
| `import <folder, ZIP or phone backup>` | [takes over an archive](Moving-from-paperless-ngx) |
| `export <folder>` | writes everything in the format of paperless-ngx |
| `reindex` | builds the search index anew |

Files outside the container have to be made visible to it, e.g. with `docker compose run --rm -v /path:/export:ro whitepaper import /export`.

## Backups

| Command | What it does |
|---|---|
| `backup run [--target local\|pbs]` | makes one now |
| `backup list` | local archives and Proxmox snapshots |
| `backup verify <file>` | reads an archive completely and checks it |
| `backup key` | the encryption key for Proxmox Backup Server |
| `restore` | [restores one](Backups-and-Restoring#restore-a-local-archive), while the server is off |

## Phones

| Command | What it does |
|---|---|
| `phone list` | the phones, and the server's key as the app shows it |
| `phone approve <code>` | [pairs a phone](Phones-without-a-VPN#pair-a-phone) |
| `phone remove <id\|all>` | shuts one out, or all |

`whitepaper --version` says version, licence and where the source code is.
