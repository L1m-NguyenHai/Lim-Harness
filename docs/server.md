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
                          [--parallel N] [--context N] [--model NAME] [--think]
                          [--cert FILE --key FILE | --behind-proxy]
open-harness-server check [--upstream URL] [--model NAME]
open-harness-server user add NAME | list | disable NAME | enable NAME | reset NAME
open-harness-server activity [N]
```

`check`, `user` and `activity` take `--data DIR` too (`check` reads nothing from it). Without it the data is in `%LOCALAPPDATA%\OpenHarness\server`, or `~/.local/share/OpenHarness/server` (`$XDG_DATA_HOME`) on Linux.

- `--listen` on anything but loopback needs `--cert/--key` or `--behind-proxy`; otherwise it refuses to start.
- `user add` and `user reset` print a one-time join code (valid 24 hours). The person picks their own password; the administrator never knows it.
- `disable` ends that person's sessions, access keys and running answers at once, also while `serve` runs as another process (it looks four times a second). `reset` does the same and removes the password.
- `--behind-proxy`: the proxy ends HTTPS and must write the client's address as the last entry of `X-Forwarded-For`; rate limits count that. The server itself must then only be reachable through the proxy, or the header can be forged.
- The upstream does not have to be up when the server starts. It is recognised as Ollama or as another server at the first request that needs it.
- `check` asks the model server what a chat will ask of it and prints, in Vietnamese: whether it answers and what it is, its models with their window, tools and pictures, and a short test answer with its time; each problem comes with one line on how to fix it. It exits with 1 when chat does not work. It takes the upstream key from the same variable as `serve` and never prints it.
- `--context` (default 8192 tokens) is the window of phone chats: `num_ctx` for Ollama, less when a vLLM says it was started with less. `--model` is the model offered first.
- Phone answers come without thinking first, because everyone shares one queue: on the test machine (RTX 5070, qwen3.5:9b) the same three-sentence answer took 81 tokens and 0.9 s without it, 1,429 tokens and 14.4 s with it. `--think` allows it for Ollama; for vLLM see below. `/v1` requests are never changed.
- `--web` files are read once at start; restart after replacing them. It defaults to a `web` folder beside the binary. The upstream key, when needed, is read from `OPEN_HARNESS_UPSTREAM_KEY`, never from the command line.

## Data

- `DATA/server.sqlite3`: people, sessions, access keys, join codes, activity log.
- `DATA/people/<uuid>.sqlite3`: one database per person with their chats. A request only ever opens the database of the person it is signed in as.
- All are opened with `harness_store::open` (encrypted). One key per system user, shared with the desktop app and the CLI of that user: see "Backup" below.
- Pictures are kept with their message; only their number is returned.
- Passwords: Argon2id. Session tokens, access keys and join codes: 256 random bits (join codes 80 bits, typed by hand), stored as SHA-256 only.
- The activity log keeps who, when, which model, token counts and outcome, for 90 days. Never prompts, answers, titles or search words.
- `DATA/server.lock` keeps a second server off the same folder.

### Backup

The data cannot be opened without its key, and the key is not in the data folder. Back up both, apart from each other:

- **Linux**: the key is `~/.local/share/OpenHarness/database.key` (`$XDG_DATA_HOME/OpenHarness/database.key`) of the user the server runs as, mode 0600. A service or container needs `HOME` or `XDG_DATA_HOME` on storage that lasts. When there is encrypted data but no key, the server says so and does not start; it never makes a new key then. Versions before this kept the key in `/tmp/OpenHarness`; move that file.
- **Windows**: the key is the credential `OpenHarness/DatabaseKey` of the user the server runs as, protected by that user's sign-in. The data folder alone cannot be opened by another user or on another machine.
- Copy `DATA` while the server is stopped (the `-wal` files belong to it).

## Web API

JSON, UTF-8. Errors: `{"error":{"code":"...","message":"..."}}` with a matching HTTP status. `code` is one of `bad_request`, `signed_out` (401), `wrong_login` (401), `forbidden` (403), `not_found` (404; also for someone else's data), `busy` (409; this chat is already answering), `too_large` (413), `too_many` (429, with `Retry-After`), `upstream` (502), `internal` (500). Messages are English; clients translate by `code`.

Sign-in uses a cookie `oh_session` (`HttpOnly; SameSite=Strict; Path=/; Max-Age=7776000`, `Secure` unless on plain loopback). A session ends after 30 days without use and after 90 days in any case. Every `/api` request other than GET must carry the header `X-Open-Harness: 1`, otherwise 403. No CORS headers are sent.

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

Limits: text 32 KB (less when the model's window is smaller: `too_large`), 4 images of 5 MB (JPEG, PNG or WebP), password 10 to 128 characters, 20 access keys. Times are unix milliseconds.

- A wrong, used or expired join code gives `wrong_login`, and so does a wrong password in `/api/password` and `/api/me/data`.
- `too_many` at sign-in: 10 failures per name, 30 per address, in 15 minutes.
- `model` may be left out (the default is used). `default` is `""` when there is no model.
- The text of a `running` message is `""`: read its events from 0. A `stopped` or `failed` message keeps what was written.
- Images go to models with `vision`; others give `bad_request`. Ollama says which models see. Another server is asked with one tiny picture and one token per model (again after 10 minutes); when the answer is not clear, `vision` is false. Clients should scale photos down (about 1600 px): a large one may not fit the model's window.

### Events of one answer

An answer belongs to the server, not to the connection: a phone that locks its screen reconnects with `from` set to the last number it saw plus one. Each event is `id: N`, `data: {json}`:

| `type` | Fields |
| --- | --- |
| `queued` | `position` (1 = next); sent again when it changes |
| `started` | it is this answer's turn; the first event when nothing was running |
| `step` | `kind`: `search` or `read`, `text` (the search words or the page address) |
| `thinking` | (no text; the model is reasoning; sent once each time it starts) |
| `delta` | `text` |
| `sources` | `items`: `[{"title","url"}]`; may come again, each time the whole list |
| `done` | `message`: the final Message |
| `failed` | `error` |

Numbers start at 0. `done` (also for a stopped answer, status `stopped`) and `failed` are last; the stream then closes. A comment line is sent every 15 seconds. `Last-Event-ID` works like `from`, one higher. Events can be read for 10 minutes after the end, and not after a server restart: then the run is `not_found` and the chat has the message.

### Web search

With `web` true the model may search and read pages for up to four rounds. Search words and addresses with private values (phone numbers, email addresses, keys...) are refused, as in the desktop app. Only addresses from search results or the person's own messages are opened, only public ones, and every redirect is checked. Results come from SearXNG at `LIM_SEARXNG_URL` (default `http://127.0.0.1:8888`), else DuckDuckGo, else Bing. The machine's "local only" setting turns it off.

## OpenAI-compatible API

`GET /v1/models` and `POST /v1/chat/completions` (streamed or not), with `Authorization: Bearer oh_...`. Requests go to the upstream unchanged except for the upstream's own key, and wait in the same queue. Errors use OpenAI's shape. Nothing of the content is kept.

- Only access keys work here, never the cookie; and keys do not work in `/api`.
- Models Ollama passes on to its cloud are not listed and are refused. A body that names `model` or `stream` twice is refused.
- Pictures, audio and video must be inside the request as `data:` URLs. A body whose messages name an address (`http:`, `file:`...) in a field like `image_url` is refused with 400: the model server would fetch it from inside the company's network.
- A waiting request gets no bytes until its turn, so clients need a generous timeout. When the client disconnects, its turn ends.
- Ollama's `/v1` cuts requests to its default window, whatever the client sends. Agents need more than that: start Ollama with `OLLAMA_CONTEXT_LENGTH` (for example 32768) on the server. `--context` does not apply here.

## Queue

`--parallel` answers run at once (default 1 for Ollama, 8 for other servers). For more with Ollama, raise `OLLAMA_NUM_PARALLEL` as well. vLLM takes far more than 8 by itself (`--max-num-seqs`, at least 256 by default on a GPU) and is limited by memory: its log says at start `Maximum concurrency for N tokens per request`; `--parallel` can go up to about that number. The rest wait, taking turns between people, so one person's twenty requests do not hold everyone else up. At most 4 waiting per person, then `too_many`.

A model server that sends nothing for 2 minutes in a chat, or 5 minutes in a streamed `/v1` answer, ends that answer, and no answer holds its turn for more than 20 minutes.

## vLLM

vLLM answers many people at once by batching their requests. What follows was checked against the documentation and source of **vLLM v0.35.0**, not against a running vLLM; run `check` after every change.

**Hardware.** Linux (or WSL 2) and an NVIDIA GPU with a driver new enough for CUDA 13.2, which the image uses. The model in the recipe, `Qwen/Qwen3.5-4B`, is listed by vLLM for a single 16 GB GPU. vLLM reserves most of the GPU's memory when it starts, so nothing else should need that GPU.

```
cd deploy/vllm
cp .env.example .env            # put your own random key in it
docker compose up -d            # the first start downloads the image (about 10 GB) and the model
docker compose logs -f          # wait for "Application startup complete."

export OPEN_HARNESS_UPSTREAM_KEY=...   # the same key
open-harness-server check --upstream http://127.0.0.1:8000
open-harness-server serve --upstream http://127.0.0.1:8000
```

**Flags that matter**, set in `docker-compose.yml`. The parsers belong to the model; change them with it.

| Flag | Without it |
| --- | --- |
| `--enable-auto-tool-choice --tool-call-parser NAME` | Every request with tools is refused: the desktop app and CLI cannot work on files, and phones get one plain web search instead of several. `qwen3_coder` for Qwen3.5, `hermes` for Qwen3, `gemma4` for Gemma 4 (which also needs the `--chat-template` named in vLLM's recipe) |
| `--reasoning-parser NAME` | The reasoning comes as part of the answer. Phones hide it when it starts with `<think>`, but some models leave that tag out. `qwen3` for Qwen3 and Qwen3.5, `gemma4` for Gemma 4 |
| `--default-chat-template-kwargs '{"enable_thinking": false}'` | Qwen3 and Qwen3.5 think before every answer. Set it for quicker answers |
| `--max-model-len N` | The model's full window is used, which may not fit in memory. Phone chats keep to the smaller of this and `--context` |
| a model that reads pictures, without `--language-model-only` | Phones offer no pictures |
| `--allowed-media-domains none.invalid` | vLLM fetches any address a request names. This server refuses such requests already; the flag is the second lock |

**Security.** Only this server may reach vLLM's port. `--api-key` (or `VLLM_API_KEY`) guards only paths under `/v1`, `/v2`, `/inference` and `/cohere`; others, among them `/invocations`, which also runs the model, stay open. The recipe therefore binds the port to `127.0.0.1`. When vLLM runs on another machine, let its firewall accept this server's address alone, and put HTTPS or a private network between the two: over plain HTTP the chats and the key can be read on the way.

**When Ollama is the better choice**: Windows or macOS without WSL, no NVIDIA GPU or a small one, GGUF models, several models that take turns on one GPU, or only a few people. vLLM pays off when many people ask at the same time and one model serves them all.
