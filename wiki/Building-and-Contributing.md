Bug reports, ideas and changes are welcome. [CONTRIBUTING.md](https://github.com/RayvenClaw/whitepaper/blob/main/CONTRIBUTING.md) says what a change should look like, and
[docs/development.md](https://github.com/RayvenClaw/whitepaper/blob/main/docs/development.md) has every command for building, testing and releasing.

## In short

| Part | Where | Made with |
|---|---|---|
| server | [`src/`](https://github.com/RayvenClaw/whitepaper/tree/main/src) | Rust, axum, SQLite |
| web UI | [`frontend/`](https://github.com/RayvenClaw/whitepaper/tree/main/frontend) | Preact, TypeScript; built into the server |
| Android app | [`mobile/`](https://github.com/RayvenClaw/whitepaper/tree/main/mobile) | Rust, Slint |
| plans | [`openspec/`](https://github.com/RayvenClaw/whitepaper/tree/main/openspec) | one folder per change: why, how, and what it has to do |

Build the image from the source and run it:

```sh
git clone https://github.com/RayvenClaw/whitepaper.git && cd whitepaper
docker compose up -d --build
```

## Rules worth knowing before you start

* A change of behaviour begins in `openspec/changes/<id>/`. For anything larger, open an issue first.
* What the web UI can do, the app can do. A change in `frontend/` comes with one in `mobile/`.
* A new feature has a test, and a fixed bug one that fails without the fix.
* What a user sees or sets is described in `docs/`, and gets a line in the changelog.
* No password, host name or real document in code, tests or commit messages.

## This wiki

The pages are in the folder [`wiki/`](https://github.com/RayvenClaw/whitepaper/tree/main/wiki) of the repository, and are published from there when `main` changes. Change them there:
what is changed on the website is overwritten the next time. Something wrong or missing? [Open an issue](https://github.com/RayvenClaw/whitepaper/issues).
