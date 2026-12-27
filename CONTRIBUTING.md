# Contributing

Thank you for looking. [`openspec/project.md`](openspec/project.md) has the goals and conventions of the project, and [docs/development.md](docs/development.md) says how to
build and test it.

## Bugs and ideas

Open an issue. For a bug say which version you run (`whitepaper --version`, or *Settings → About*), what you did, and what happened. Lines of the log help.
Please take out names, addresses and titles of documents first, and never attach a real document or a copy of a database.

If an app or a script works with paperless-ngx but not with whitepaper, that is a bug, unless [compat-exceptions.md](compat-exceptions.md) lists it.

## Changes

* One thing per commit. The first line says what it does ("Read every page of a TIFF file"), the text below why.
* A change of behaviour begins in `openspec/changes/<id>/`: why, how, and what it has to do, with scenarios. For anything larger open an issue before you write code.
* A new feature has a test, and a fixed bug one that fails without the fix.
* **What the web UI can do, the app can do.** Whoever adds or changes something in `frontend/` does the same in `mobile/`, in the same change. `npm test` in `frontend` names
  what is missing.
* Dependencies are few, and the latest stable release when they are added. Their licence has to go with the GPL; `cargo deny` checks that.
* A migration takes the next free number in `migrations/`. One that was released is never changed.
* What a user sees or sets is described in [`docs/`](docs) and gets a line in [CHANGELOG.md](CHANGELOG.md), under *Unreleased*. If the [wiki](docs/development.md#the-wiki) explains it, change that, too.
* No password, token, host name or real document in code, tests or commit messages.

Run the checks for what you changed before you send it ([how](docs/development.md)): on GitHub they run for a release only.

## Security

Do not open a public issue for a security problem. See [SECURITY.md](SECURITY.md).

## Licence

whitepaper is under the [GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`). By contributing you agree that your contribution is published under the
same licence. Code from other projects needs a licence that allows that, and a note where it came from.
