# Security

## Reporting a problem

Please do not open a public issue. Use *Security → Report a vulnerability* on the GitHub page of this repository, which only the maintainer sees. Say which version you
run (`whitepaper --version`), what you did and what happened. A description is enough: do not send real documents, passwords or a copy of a database.

Only the newest release gets fixes, so please try that one first.

## What it protects, and how

* Every API route needs a session, a token or a password, except for signing in, share links, the health check and `/api/schema/`. Documents, labels and views are
  shown only to those who may see them.
* Passwords are hashed with Argon2, tokens are stored as hashes. Two-factor sign-in with recovery codes is there; failed sign-ins are throttled and logged.
* Sessions are HttpOnly cookies with protection against CSRF.
* App and server speak TLS 1.3 with a key on each side, also over plain `http://`. A token works only together with the phone's key
  ([details](docs/phones.md)).
* The image runs without root and works with a read-only file system and without any capabilities, as the compose files set it up.
* `cargo deny` checks dependencies for known problems before every release.

## What it does not protect

* Documents, the database and the keys lie unencrypted in the data and media folders. Whoever can read those can read everything. Backups can be encrypted.
* The web UI speaks plain HTTP. If it is reachable from anywhere but your own network, put a reverse proxy with HTTPS in front of it.
