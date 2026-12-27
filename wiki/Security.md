## Your account

* **Two-factor sign-in**: *Settings → Security → Set up two-factor authentication*, with any authenticator app. Keep the recovery codes somewhere else; each works once.
* **Active sessions** lists the browsers that are signed in, and ends them. One that is not used for 14 days ends by itself.
* **Phones** lists the phones, and removes them.
* **API token**: a new one ends the old ones. With two-factor sign-in, scripts need a token; name and password alone are refused.

## The server

* Keep it in your own network or VPN. If it has to be public, only [with HTTPS](HTTPS-and-Access-from-Outside).
* [Update](Updating): only the newest release gets fixes.
* Give everybody [an account of their own](Users-and-Permissions).
* Do not give the container more rights than the compose file does. It runs without root, with a read-only file system.

## What is protected, and what is not

| Protected | |
|---|---|
| passwords | hashed with Argon2 |
| tokens and sessions | stored as hashes |
| app and server | TLS 1.3 with a key on each side, also over plain `http://` |
| guessing passwords | throttled, and logged |
| backups | encrypted, if you set a passphrase or key |

| **Not** protected | What you can do |
|---|---|
| documents, database and keys on the disk are not encrypted | encrypt the disk; let nobody else read the volumes |
| the web UI speaks plain HTTP | a reverse proxy with HTTPS, or a VPN |

Text recognition and learning run on your own computer. No document is sent to anybody.

## Report a problem

Not in a public issue, please, but as [SECURITY.md](https://github.com/RayvenClaw/whitepaper/blob/main/SECURITY.md) says.
