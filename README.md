<div align="center">

<img src="docs/images/logo.svg" width="88" alt="Open Harness">

# Open Harness

**A privacy-first AI workspace that runs on your own Windows PC.**

[![CI](https://github.com/L1m-NguyenHai/Open-Harness/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/L1m-NguyenHai/Open-Harness/actions/workflows/ci.yml)
[![MIT licence](https://img.shields.io/badge/license-MIT-4650d2)](LICENSE)
![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-4650d2)
![Tauri 2, Rust, React](https://img.shields.io/badge/Tauri%202-Rust%20%2B%20React-4650d2)

<kbd>&nbsp;<b>English</b>&nbsp;</kbd> <a href="README.vi.md"><kbd>&nbsp;Tiếng Việt&nbsp;</kbd></a>

[Quick start](#quick-start) · [Privacy](#privacy) · [Plugins](#plugins) · [CLI](#cli) · [Server and phones](#server-and-phones) · [Architecture](#architecture) · [Documentation](#documentation)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/chat-dark.png">
  <img src="docs/images/chat.png" alt="A chat with a model on this machine, with the diagram it drew next to the answer">
</picture>

</div>

Open Harness chats, works with your files and code, searches the web and remembers what matters, using [Ollama](https://ollama.com) models on your own machine. When you choose an online model instead, personal data is masked before the request leaves. New abilities come as plugins, and you can remove any of them.

It comes as a **desktop app** and a **command line tool** that share the same chats, memory and plugins, in English and Vietnamese.

> [!NOTE]
> Open Harness is a graduation project under active development. There is no installer yet, so you build it from source.

## Highlights

- **Local by default.** Chats with a local model never leave your PC, and they are stored encrypted.
- **Masked when online.** ChatGPT, OpenAI, OpenRouter, OpenCode Zen, Ollama cloud and any OpenAI-compatible server on another machine all go through one privacy filter, and you can see exactly what was sent.
- **Agents that ask first.** Agent works with files and web pages, Code edits a project and runs commands. Writing, clicking and running commands need your approval.
- **Memory you own.** Useful facts are kept in the app or as plain Markdown in your Obsidian vault.
- **Models that fit your PC.** Cookbook reads your RAM and VRAM and suggests models that will run well.
- **Built from plugins.** Eleven come with the app, from diagrams and scientific papers to a 3D avatar. Write your own in JavaScript.
- **Ask about the page you are on.** An extension for Chrome, Edge and Brave shares only the tab you click, or lets the model ask before it reads or opens one.

## Quick start

You need Windows 10 or 11 with:

- [Ollama](https://ollama.com/download/windows)
- [Node.js](https://nodejs.org/) 22.18 or later and [Git](https://git-scm.com/downloads/win)
- [Rust](https://rustup.rs/) (MSVC) and Visual Studio Build Tools with **Desktop development with C++**
- [Strawberry Perl](https://strawberryperl.com/), to build the encrypted database

```powershell
git clone https://github.com/L1m-NguyenHai/Open-Harness.git
cd Open-Harness
powershell -NoProfile -ExecutionPolicy Bypass -File .\start.ps1
```

The script tells you what is missing, installs the dependencies and opens the app. The first build takes several minutes longer than later ones.

Then, in the app:

1. Click **English** at the bottom of the sidebar; the app starts in Vietnamese.
2. Open **Cookbook → Get models** and download one that fits your machine.
3. Choose it in the top bar and say hello.
4. Open **Plugins → Install base plugins** to add the basics.

Agent works best with a tool-calling model of 7B or more; `qwen3.5:9b` (6.6 GB) fits a 12 GB graphics card. With a smaller or online chat model, Agent also needs `granite4:3b` (about 2 GB) to read your requests; install it in **Settings → Setup**. The [setup guide](docs/getting-started.md) covers web search, build options and common problems.

![Cookbook suggesting models for this machine](docs/images/cookbook.png)

## Privacy

With an online model, the text you send is checked on your machine first:

| You write | The online model receives |
| --- | --- |
| Email `lan.pham@example.com` or call `0912 345 678` | Email `[EMAIL_1]` or call `[PHONE_1]` |

The answer comes back with the labels, and your machine puts the real values back.

- **Check it yourself.** *See what was sent out* under an answer compares your message with what left the machine.
- **Go fully offline.** One switch blocks every outside connection, for the app and the CLI alike.
- **Passwords and keys are stopped,** not masked: a new message that contains one is not sent.
- **Encrypted at rest** with SQLCipher; the key is kept in Windows Credential Manager.

In our test with made-up values, none of the 152 requests holding structured data such as emails, phone and card numbers leaked a value.

> [!IMPORTANT]
> Names of people and organisations, and usernames, are masked only when you turn on name recognition (NER) in Settings, and it can still miss some. The cases that did leak are listed in the [leak evaluation](docs/leak-eval.md).

[How the filter works](docs/privacy.md)

## Plugins

![The Plugins page, with the Base and Connections groups](docs/images/plugins.png)

| Plugin | What it adds |
| --- | --- |
| **Roles** | Code review, Translator, Tutor and Editor modes |
| **Diagrams** | Mermaid diagrams next to the chat, editable, saved as SVG or PNG |
| **Scientific papers** | Search on Crossref and arXiv, with IEEE, APA and BibTeX citations |
| **GitHub** | Repositories, issues, pull requests and CI results |
| **Kev decision model** | A small local model that reads requests for Agent |
| **Avatar 3D** | A VRM character whose expression follows the answer |
| **Jev (online)** | TypeSafe AI's decision model, with masked questions |
| **Discord, Slack** | Read and send messages |
| **Google Drive, Jira Cloud** | Read files and issues, create files and comments |

Nothing installs itself. Plugin code runs in a sandbox, can reach only the addresses it declares, cannot read your files, and needs your approval to write or send. Roles, Diagrams, Avatar 3D and the decision models work in the desktop app only.

```powershell
open-harness plugins new notes        # start your own plugin from a template
open-harness plugins validate .\notes
open-harness plugins pack .\notes
```

[Plugin guide](docs/plugins.md) · [Use an MCP server](docs/mcp-client.md) · [Connecting services](docs/connections.md)

### Choosing the decision model

Before acting, Agent works out what you are asking for. A local chat model of 7B or more does this itself; otherwise a small model does. You can swap that one, and measure the choice in **Cookbook → Test room**:

| Model | Right action, of 84 requests | Time per request |
| --- | --- | --- |
| `qwen3.5:9b` as the chat model | 82 | 0.8 s, GPU |
| Qwen3-VL 8B as the chat model | 77 | 0.6 s, GPU |
| `granite4:3b` | 66 | 4–5 s, CPU |
| Kev 4B (plugin) | 82 | 1.7 s, CPU |

We wrote the requests ourselves, mostly in Vietnamese, so read this as a comparison inside the app rather than a general benchmark. [More details](docs/agent-web.md)

## CLI

```powershell
open-harness                          # chat in the current folder
open-harness run --model granite4:3b "Summarise this repo's architecture"
open-harness cookbook                 # models that fit this machine
open-harness privacy local-only on    # block every outside connection
open-harness mcp                      # share the memory with other agents over MCP
```

**Plan** mode only reads; **Build** mode edits files and runs tasks after you approve. Build the CLI with `.\scripts\build-cli.ps1`. [CLI guide](docs/cli.md) · [MCP](docs/mcp.md)

## Server and phones

A company can run the models on one machine and let everyone use them. Phones get a chat client, as a web page or a small Android app; the desktop app and CLI connect with a personal access key, while files, commands and approvals stay on each person's own machine.

```powershell
cargo build --release --manifest-path crates/harness-server/Cargo.toml
npm run build:mobile                  # the phone client, into dist-mobile
$server = ".\crates\harness-server\target\release\open-harness-server.exe"
& $server check                       # does the model server work?
& $server user add lan                # prints a one-time join code
& $server serve --web dist-mobile --listen 0.0.0.0:8740 --cert cert.pem --key key.pem
```

Everyone has their own encrypted database, and requests take turns person by person. With `qwen3.5:9b` on an RTX 5070, ten people asking for a three-sentence answer at the same moment were all answered within 10 seconds.

> [!IMPORTANT]
> Phone chats are stored on the server. Whoever runs it can technically read them, and the client tells people so.

Models run in Ollama, or in vLLM for more people at once; the vLLM setup is checked against its documentation and source, not yet against a running one. [Server guide](docs/server.md) · [Phone client](docs/mobile.md) · [Making a release](docs/releasing.md)

## Architecture

```mermaid
flowchart LR
  APP["Desktop app<br/>Tauri, React"] --> SHARED["Shared Rust crates<br/>models, memory,<br/>plugins, encrypted storage"]
  CLI["CLI"] --> SHARED
  SHARED --> LOCAL["Ollama<br/>on this machine"]
  SHARED --> PRIV["Privacy filter<br/>masks, logs, can block"]
  PRIV --> NET["Online models<br/>and services"]
```

<details>
<summary><b>Repository layout</b></summary>

| Folder | Contents |
| --- | --- |
| `src/` | React interface and its translations |
| `src-tauri/` | Desktop app: chats, agent, tools, browser, plugin panels |
| `crates/` | CLI and shared crates: `core` (models, Cookbook), `memory`, `plugins` (QuickJS sandbox), `privacy`, `store` (SQLCipher), `server` |
| `mobile/`, `android/` | Phone client, and the Android app around it |
| `site/` | Download website |
| `deploy/vllm/` | Docker recipe for vLLM |
| `plugins/` | Bundled plugins |
| `extension/` | Chrome and Edge extension |
| `sdk/plugin/` | Template, types and JSON Schema for plugin authors |
| `docs/` | Documentation |

</details>

<details>
<summary><b>Build and test</b></summary>

```powershell
npm ci
npm run tauri dev                     # run while developing
npm run build                         # types and interface
npm run test:i18n                     # one of the test:* checks in package.json
cargo test --manifest-path crates/harness-plugins/Cargo.toml
npm run tauri build -- --no-bundle    # release build
```

Each crate has its own lockfile and is tested on its own. The `src-tauri` tests need `npm run build` first. CI runs everything on each pull request.

</details>

## Limitations

- The desktop app and CLI are Windows only, and builds are not signed. The server is meant for Linux too but has not been built there yet.
- Small models can be wrong or skip instructions. The app shows each tool step and warns when an answer has no web source.
- Images are never sent to online models. A vision model on your machine reads them, you check the text, and only the masked text is sent. ChatGPT plan models do not take images yet.
- Losing the key in Windows Credential Manager means losing the saved chats.

## Documentation

The documents are in Vietnamese for now.

[Setup](docs/getting-started.md) · [Desktop app](docs/desktop.md) · [Agent and web](docs/agent-web.md) · [Browser extension](docs/browser-extension.md) · [Cookbook](docs/cookbook.md) · [Memory](docs/memory-v1.md) · [Model parameters](docs/inference-panel.md)

Contributions are welcome: work on a branch and open a pull request into `main`. Rules for AI agents working in this repo are in [AGENTS.md](AGENTS.md).

## Licence

[MIT](LICENSE) © 2026 Nguyễn Hồng Nguyên Hải and Châu Quang Huy.

The licence covers this repository's code, not the models you download; the NER model is for non-commercial use only. The interface layout is inspired by Odysseus. Diagrams bundles [Mermaid](https://github.com/mermaid-js/mermaid), and Avatar 3D bundles three.js and three-vrm, all MIT.
