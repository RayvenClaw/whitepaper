whitepaper speaks the REST API of paperless-ngx 3.6 (API version 10), so [its documentation](https://docs.paperless-ngx.com/api/) applies.
What differs on purpose is in [compat-exceptions.md](https://github.com/RayvenClaw/whitepaper/blob/main/compat-exceptions.md). Apps and libraries for paperless-ngx need only the new address.

The examples use `http://localhost:8000`.

## Sign in

Make a token under *Settings → Security → API token*, or ask for one:

```sh
curl -s -H 'Content-Type: application/json' \
  -d '{"username": "admin", "password": "…"}' http://localhost:8000/api/token/
```

Send it with every request. With two-factor sign-in, use the token from the settings.

```sh
TOKEN=…
curl -s -H "Authorization: Token $TOKEN" http://localhost:8000/api/statistics/
```

## Send a document

```sh
curl -s -H "Authorization: Token $TOKEN" \
  -F document=@bill.pdf -F title='Power bill' -F tags=3 \
  http://localhost:8000/api/documents/post_document/
```

`title`, `created`, `correspondent`, `document_type`, `storage_path`, `tags`, `archive_serial_number` and `custom_fields` can be left out. Labels are given by their IDs.
The answer is the ID of a task. Ask how far it is:

```sh
curl -s -H "Authorization: Token $TOKEN" "http://localhost:8000/api/tasks/?task_id=<id>"
```

## Find and fetch

```sh
# search
curl -s -H "Authorization: Token $TOKEN" "http://localhost:8000/api/documents/?query=power+bill"
# filter: with tag 3, from 2026, newest first
curl -s -H "Authorization: Token $TOKEN" \
  "http://localhost:8000/api/documents/?tags__id__all=3&created__year=2026&ordering=-created"
# the searchable PDF; add ?original=true for the file as it was sent
curl -s -H "Authorization: Token $TOKEN" -o bill.pdf http://localhost:8000/api/documents/12/download/
```

## Change

```sh
curl -s -X PATCH -H "Authorization: Token $TOKEN" -H 'Content-Type: application/json' \
  -d '{"title": "Power bill March", "correspondent": 5}' http://localhost:8000/api/documents/12/
```

## Good to know

* Bodies are JSON, except for uploads and `/api/token/`. Others are answered with 415.
* An address of the API ends with a slash.
* `Accept: application/json; version=10` chooses the version of the API.
* `X-Version` in the answer is the version of paperless-ngx that apps are told; `X-Whitepaper-Version` is the real one.
* `GET /healthz` answers `ok` without signing in, for monitoring.
