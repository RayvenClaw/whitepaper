# Development

How to build, test and release whitepaper. What a change should look like is in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Where things are

| Path | What is there |
|---|---|
| `src/` | the server, in Rust: `api/` (the API), `ingest.rs`, `ocr.rs`, `render.rs`, `pdfops.rs` (taking in and changing documents), `search.rs`, `import.rs`, `backup.rs`, `phone.rs` (mutual TLS) |
| `migrations/` | the database schema, one file per change |
| `frontend/` | the web UI, in Preact and TypeScript; it is built into the server's binary |
| `mobile/` | the Android app, a workspace of its own: `core/` (library, sync, scanner, backup; no screens), `app/` (screens in Slint, and what Android needs in Java) |
| `docker/` | the toolchain images, the checks and the smoke test |
| `scripts/` | end-to-end tests against a running server, and a benchmark of automatic filing |
| `openspec/` | goals and conventions ([`project.md`](../openspec/project.md)), and one folder per change with why, how and what it has to do |
| `wiki/` | the pages of the [wiki](https://github.com/RayvenClaw/whitepaper/wiki), see [below](#the-wiki) |
| `compat-exceptions.md` | where the API differs from paperless-ngx on purpose |

## Server and web UI

With Rust, Node, Tesseract (`deu` and `eng`) and [pdfium](https://github.com/bblanchon/pdfium-binaries/releases) (`PAPERLESS_PDFIUM_LIB`) on the computer:

```sh
cd frontend && npm ci && npm run build   # the web UI is embedded at compile time
cd .. && cargo test && cargo run -- serve
```

Or in containers, which need only Docker. This is what runs before a release, on what is committed:

```sh
docker build -f docker/dev.Dockerfile -t whitepaper-dev .
git archive HEAD | docker run --rm -i -v wp-cargo:/cargo -v wp-target:/target whitepaper-dev \
  sh -euc 'mkdir /tmp/src && tar -x -m -C /tmp/src && cd /tmp/src && sh docker/check-rust.sh'     # format, licences, clippy, tests

docker build -f docker/web.Dockerfile -t whitepaper-web-dev .
git archive HEAD | docker run --rm -i whitepaper-web-dev \
  sh -euc 'mkdir /tmp/src && tar -x -C /tmp/src && cd /tmp/src/frontend && npm ci && npm run typecheck && npm run lint && npm test && npm run build'

docker compose -f compose.test.yaml run --rm --build smoke   # builds the image and tries it without any rights
docker compose -f compose.test.yaml down -v
```

`npm test` also checks that the app can do [everything the web UI can](../openspec/project.md#rule-the-app-can-do-what-the-web-ui-can).

## Android app

Everything runs in the image of `docker/mobile.Dockerfile`:

```sh
docker build -f docker/mobile.Dockerfile -t whitepaper-mobile-dev .
run="docker run --rm -v $PWD/mobile:/src -v wp-mobile-cargo:/cargo -v wp-mobile-target:/target --user 0:0 whitepaper-mobile-dev"
$run sh check.sh                                  # format, licences, clippy, tests including the screens
$run env SCREENSHOTS=/src/target/shots cargo test -p whitepaper-mobile   # pictures of every screen
$run env VERSION=v0.0.1 sh build-apk.sh /src/app-unsigned.apk            # ABI=x86_64 for an emulator; then sign-apk.sh
```

## End-to-end tests

They need a running, disposable server, and what they upload is made up:

```sh
scripts/smoke.sh URL USER PASS                # the most important routes answer
scripts/routes_check.py URL USER PASS         # every paperless-ngx route exists
scripts/fixtures.py FX                        # draws the documents the next two upload
scripts/e2e_compare.py REF OURS USER PASS FX  # same scenario against real paperless-ngx and whitepaper, diffed
node scripts/e2e_ui.cjs URL USER PASS FX      # the web UI in a browser (Playwright)
node scripts/e2e_import_ui.cjs URL USER PASS ZIP   # import page with a real paperless-ngx export (fresh whitepaper)
node scripts/e2e_backup_ui.cjs                # the backup page; what it takes is in its first lines
scripts/e2e_backup.py URL PASS REPO FINGERPRINT PBSPASS   # backups against a real Proxmox Backup Server + local archives + restores
scripts/fuzz_api.py URL USER PASS             # every request with one wrong value, 30 000 in all: none may be an error 500 (with three PDFs)
# in mobile/: the app's screens against a real server
WHITEPAPER_E2E_URL=http://… WHITEPAPER_E2E_PASSWORD=… cargo test -p whitepaper-mobile --test e2e
```

The last comparison with a real paperless-ngx is in [compat-exceptions.md](../compat-exceptions.md#verified-against-a-real-paperless-ngx-360).

## How well it files

`scripts/bench_filing.py` measures automatic filing from outside, so that versions can be compared. It needs Python 3 and Linux, downloads real, public documents once (about 330 MB, checked
against checksums; they never become part of the repository), and starts each program with an empty archive:

```sh
scripts/bench_filing.py before=path/to/old/whitepaper after=target/debug/whitepaper
```

| Documents filed before | What is measured | 1.4.0 | now |
|---|---|---|---|
| 407 scanned receipts | the shop, if it is known: right / wrong | 99 / 1 % | 99 / 1 % |
| | a shop nobody has made yet: given a wrong one | 10 % | 10 % |
| | the date: right | 100 % | 100 % |
| the same, without the names of the shops | the shop, if it is known: right / wrong | 84 / 0 % | 84 / 0 % |
| 100 scanned papers | which of ten types: right / wrong / suggested | 48 / 12 / 0 % | 58 / 9 / 22 % |
| 500 scanned papers | the same | 61 / 12 / 0 % | 70 / 10 / 18 % |
| 2000 scanned papers | the same | 65 / 10 / 0 % * | 75 / 7 / 15 % |
| 100 German news articles | which of nine sections: right / wrong / suggested | 15 / 1 / 0 % | 49 / 9 / 29 % |
| 300 German news articles | the same | 60 / 18 / 0 % | 61 / 10 / 25 % |
| 2000 German news articles | the same | 70 / 13 / 0 % | 77 / 9 / 12 % |
| 1500 English messages, up to 15 of 90 subjects | tags: right of those given / found of all | 89 / 80 % | 92 / 86 % |
| 2000 news articles | processor time to learn | 0.3 s | 2.2 s |
| all | processor time for a new text document | 9 to 11 ms | 11 to 25 ms |

"Suggested" are documents that were left without a type, but whose page offers the right one among three. The rest is left open. \* 1.4.0 stopped at one of these papers; this is 1.4.0 with that fixed.

News articles are harder to tell apart than letters. The numbers move by a point or two from run to run, as several documents are taken in at once. The documents are split by a checksum of
their names: improve things with `--part dev`, and use `--part test` (the default) only for the result.

`whitepaper evaluate` does the like with the documents of an archive.

## The wiki

The [wiki](https://github.com/RayvenClaw/whitepaper/wiki) is the guide for those who use and run whitepaper; `docs/` stays the reference. Change its pages in `wiki/`, not on
the website: when a change there reaches `main`, `.github/workflows/wiki.yaml` publishes the folder and overwrites what the wiki held. The name of a file is the title of its
page, with dashes for spaces. Links between pages have no `.md`, and a new page also goes into `_Sidebar.md`.

## Releases

Give the version its section in [CHANGELOG.md](../CHANGELOG.md), then push a tag:

```sh
git tag v1.2.3 && git push origin v1.2.3
```

Two workflows run on GitHub, only for `v*` tags. A failure of one does not hold up the other.

**`container`** runs the checks of server and web UI, and builds and smoke-tests the image beside them. When all of that passes, it publishes the
tested image (linux/amd64) as `:v1.2.3`, `:latest` and `:sha-<commit>`, with a provenance attestation and an SBOM. Where it goes is read from the
repository's *Settings → Secrets and variables → Actions*, and none of these has to be set:

| Name | Kind | What it is | Without it |
|---|---|---|---|
| `REGISTRY` | variable | the registry's host, without `https://` | `ghcr.io` |
| `IMAGE_NAME` | variable | the image's name there, without a tag | `<owner>/<repository>` |
| `REGISTRY_USER` | variable | who signs in | whoever pushed the tag |
| `REGISTRY_TOKEN` | secret | their password or access token | the token GitHub gives each run, for `ghcr.io` only |

If the image of the first release on `ghcr.io` cannot be pulled without signing in, make it public once: open the package from the repository's
page, then *Package settings → Change visibility*.

**`android`** runs the checks of the app, builds and signs the APK, and attaches it with its SHA-256 sum to the release of the tag. The tag has to look like
`v1.2.3`: Android installs an update only if its number is higher. Started by hand (*Actions → android → Run workflow*) it does the same without
signing and releasing. It needs two secrets:

| Name | What it is |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | the signing key |
| `ANDROID_KEYSTORE_PASSWORD` | its password |

`sh mobile/new-signing-key.sh ~/whitepaper-key` makes the key, once, and says where both are. Keep it: Android installs updates only if they are
signed with the same one.

### Source code and licences

Whoever hands on the app or the image has to offer its source code, too. `SOURCE_URL` tells `mobile/build-apk.sh` and `docker build`
(`--build-arg SOURCE_URL=https://…`) where that is, for the pages *About* and for `whitepaper --version`; the workflows set it to the tag in the
repository that runs them.

`cargo deny` fails on any crate whose licence does not go with the GPL (`deny.toml`, `mobile/deny.toml`), and `npm test` does the same for what is
sent to browsers. The notices of others' works are collected by [`mobile/notices.py`](../mobile/notices.py) with every build;
in front they say where the source code of those works is, PDFium and Skia included. The image lists where the source code of its Debian and Proxmox packages is, in the versions it has
([`docker/sources.sh`](../docker/sources.sh)): `docker run --rm --entrypoint cat IMAGE /usr/share/doc/whitepaper/sources.txt`.
