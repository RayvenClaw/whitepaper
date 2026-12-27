First look into the log, and at **Tasks** in the web UI, which says for each document what went wrong:

```sh
docker compose logs --tail 100 whitepaper
```

## Starting

| What you see | What to do |
|---|---|
| `set PAPERLESS_ADMIN_PASSWORD in .env` | Set it. It has to be in the file `.env` beside `compose.yaml`. |
| It stops at once and the log names a variable | Its value is not valid. In `.env`, a comment must stand on a line of its own. |
| "Permission denied" | A folder of your computer is not writable by uid 1000: `sudo chown -R 1000 <folder>` |
| The port is in use | Set another `WHITEPAPER_HTTP_PORT`. |

## Signing in

| What you see | What to do |
|---|---|
| The password in `.env` does not work | It is only used on the very first start. [Set a new one](Command-Line#accounts). |
| "Request was throttled" | Wait a minute. |
| The authenticator's code is refused | The clock of the phone or the server is wrong. Or use a recovery code. |
| The authenticator is lost and there are no recovery codes | `whitepaper user reset-mfa <name>` |
| A script gets 401 since two-factor sign-in is on | It has to use an [API token](REST-API#sign-in). |

## Adding documents

| What you see | What to do |
|---|---|
| Files stay in the watched folder | Is it writable by uid 1000? Is the file in a subfolder, and [subfolders](Adding-Documents#the-watched-folder) are off? Did reading it fail (*Tasks*)? |
| "File type … not supported" | See [what can be added](Adding-Documents#what-can-be-added). |
| Large uploads break off behind a reverse proxy | The proxy has a limit; for nginx set `client_max_body_size 0;`. |
| Reading takes long | Choose only the languages you need. With several processor cores raise `PAPERLESS_TASK_WORKERS`. |
| The text is full of mistakes | Is the [language](Configuration#other-languages) there? Scan with 300 dpi. |

## Finding and filing

| What you see | What to do |
|---|---|
| A document is not found | Look at *Content* on its page. If the text is empty or wrong, use *File tools → Read text again*. |
| Search finds less than it should everywhere | `whitepaper reindex` |
| *Auto* does nothing | It needs examples [outside the inbox](Labels-and-Automatic-Filing#auto-learning-from-your-archive). |
| A rule does not work on older documents | Rules are for new ones. |
| Another user does not see a document | See [who can see what](Users-and-Permissions#whose-document-is-it). |

## The app

| What you see | What to do |
|---|---|
| It does not find the server | Open the same address in the phone's browser. Inside Docker, `localhost` is not your server: use its address in the network. |
| It says it is protected by the proxy's certificate only | The reverse proxy does not pass on the headers for [changing the protocol](HTTPS-and-Access-from-Outside#what-a-reverse-proxy-has-to-do). |
| It says the server lacks most documents | The server was set up anew or shows an empty database. The phone keeps its copy; answer only when you know why. |
| Uploads or notifications come late | Take the app out of Android's battery saving. |
| It asks to sign in after a restore | The server's key is not in backups. Sign in again. |

## Still stuck?

[Open an issue](https://github.com/RayvenClaw/whitepaper/issues) with the version (*Settings → About*), what you did, what happened, and the lines of the log.
Take out names, addresses and titles first, and **never attach a real document or a copy of the database**. Security problems go [another way](https://github.com/RayvenClaw/whitepaper/blob/main/SECURITY.md).
