# Open Harness Server

One machine runs the models; people use it from a phone, the desktop app or the CLI. This file is the contract between the parts.

## Where things run

| Server | The person's own machine |
| --- | --- |
| Models, queue, accounts, phone chats, web search | Files, commands, browser tabs, plugins, approvals, desktop and CLI chats |

- The **phone client** is a web page served by the server (`/`). It uses `/api`.
- The **desktop app and CLI** add the server as an OpenAI-compatible server (address `https://host/v1` and a personal access key). Tools keep running on the person's machine; the server never reaches into it.
- The upstream is Ollama or another OpenAI-compatible server (vLLM) on the company's own network. The server itself does not call hosted models.

What people must be told: chats leave their device and are kept on the server. They are encrypted on disk, but whoever runs the server can technically read them, because the model needs the plain text.

## Program

Crate `crates/harness-server`, binary `open-harness-server`.

```
open-harness-server serve [--data DIR] [--listen 127.0.0.1:8740] [--upstream URL] [--web DIR]
                          [--parallel N] [--cert FILE --key FILE | --behind-proxy]
open-harness-server user add NAME | list | disable NAME | enable NAME | reset NAME
```

- `--listen` on anything but loopback needs `--cert/--key` or `--behind-proxy`; otherwise it refuses to start.
- `user add` and `user reset` print a one-time join code (valid 24 hours). The person picks their own password; the administrator never knows it.
- `disable` ends that person's sessions, access keys and running answers at once.
- `--web` defaults to a `web` folder beside the binary. The upstream key, when needed, is read from `OPEN_HARNESS_UPSTREAM_KEY`, never from the command line.

## Data

- `DATA/server.sqlite3`: people, sessions, access keys, join codes, activity log.
- `DATA/people/<uuid>.sqlite3`: one database per person with their chats. A request only ever opens the database of the person it is signed in as.
- All are opened with `harness_store::open` (encrypted).
- Passwords: Argon2id. Session tokens, access keys and join codes: 256 random bits (join codes 80 bits, typed by hand), stored as SHA-256 only.
- The activity log keeps who, when, which model, token counts and outcome. Never prompts, answers, titles or search words.

## Web API

JSON, UTF-8. Errors: `{"error":{"code":"...","message":"..."}}` with a matching HTTP status. `code` is one of `bad_request`, `signed_out` (401), `wrong_login` (401), `forbidden` (403), `not_found` (404; also for someone else's data), `busy` (409; this chat is already answering), `too_large` (413), `too_many` (429, with `Retry-After`), `upstream` (502), `internal` (500). Messages are English; clients translate by `code`.

Sign-in uses a cookie `oh_session` (`HttpOnly; SameSite=Strict; Path=/`, `Secure` unless on loopback). Every request other than GET must carry the header `X-Open-Harness: 1`, otherwise 403. No CORS headers are sent.

| Request | Body | Answer |
| --- | --- | --- |
| `GET /api/info` | | `{"name":"Open Harness Server","version":"0.1.0","signed_in":bool}` |
| `POST /api/join` | `{"code","password","device"}` | `{"name"}` + cookie |
| `POST /api/login` | `{"name","password","device"}` | `{"name"}` + cookie |
| `POST /api/logout` | | 204 |
| `GET /api/me` | | `{"name","devices":[{"id","device","last_used","current":bool}],"keys":[{"id","label","created","last_used"}]}` |
| `POST /api/password` | `{"old","new"}` | 204; other sessions end |
| `DELETE /api/devices/{id}` | | 204 |
| `POST /api/keys` | `{"label"}` | `{"id","label","key":"oh_..."}`; the key is shown once |
| `DELETE /api/keys/{id}` | | 204 |
| `GET /api/models` | | `{"models":[{"id","name","vision":bool}],"default":"id"}` |
| `GET /api/chats` | | `{"chats":[{"id","title","updated","running":bool}]}`, newest first |
| `POST /api/chats` | | `{"id"}` |
| `GET /api/chats/{id}` | | `{"id","title","messages":[Message],"run":"id"or null}` |
| `PATCH /api/chats/{id}` | `{"title"}` | 204 |
| `DELETE /api/chats/{id}` | | 204 |
| `POST /api/chats/{id}/messages` | `{"text","model","web":bool,"images":[{"type":"image/jpeg","data":"base64"}]}` | 202 `{"run":"id"}` |
| `GET /api/runs/{id}/events?from=N` | | `text/event-stream`, see below |
| `POST /api/runs/{id}/stop` | | 204 |
| `DELETE /api/me/data` | `{"password"}` | 204; deletes all chats |

`Message`: `{"id","role":"user"|"assistant","text","model"?,"status":"done"|"stopped"|"failed"|"running","error"?:{code,message},"sources"?:[{"title","url"}],"images"?:number,"created":unix ms}`.

Limits: text 32 KB, 4 images of 5 MB (JPEG, PNG or WebP), password 10 to 128 characters. Times are unix milliseconds.

### Events of one answer

An answer belongs to the server, not to the connection: a phone that locks its screen reconnects with `from` set to the last number it saw plus one. Each event is `id: N`, `data: {json}`:

| `type` | Fields |
| --- | --- |
| `queued` | `position` (1 = next); sent again when it changes |
| `started` | |
| `step` | `kind`: `search` or `read`, `text` (the search words or the page address) |
| `thinking` | (no text; the model is reasoning) |
| `delta` | `text` |
| `sources` | `items`: `[{"title","url"}]` |
| `done` | `message`: the final Message |
| `failed` | `error` |

`done` (also for a stopped answer, status `stopped`) and `failed` are last; the stream then closes. A comment line is sent every 15 seconds.

## OpenAI-compatible API

`GET /v1/models` and `POST /v1/chat/completions` (streamed or not), with `Authorization: Bearer oh_...`. Requests go to the upstream unchanged except for the upstream's own key, and wait in the same queue. Errors use OpenAI's shape. Nothing of the content is kept.

## Queue

`--parallel` answers run at once (default 1 for Ollama). The rest wait, taking turns between people, so one person's twenty requests do not hold everyone else up. At most 4 waiting per person, then `too_many`.
