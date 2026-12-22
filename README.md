# Open Harness

<p><kbd>&nbsp;<b>English</b>&nbsp;</kbd> <a href="README.vi.md"><kbd>&nbsp;Tiếng Việt&nbsp;</kbd></a></p>

A privacy-first AI app that runs on your Windows PC and grows through plugins. Chat, read and edit code, search the web and keep a memory, all with Ollama models on your own machine. When you pick an online model, sensitive details are masked before they leave the machine.

There are two ways to use it, sharing the same data and plugins: a **desktop app** and a **CLI** for Windows Terminal. The interface comes in Vietnamese and English. This is a graduation project in progress; the repository is named Lim Harness.

![Chatting with a model on this machine, with a diagram next to the answer](docs/images/chat.png)

**Contents:** [Features](#features) · [Install and run](#install-and-run) · [First use](#first-use) · [Privacy](#privacy) · [Plugins](#plugins) · [CLI](#cli) · [Architecture](#architecture) · [Development](#development) · [Limitations](#limitations) · [Documentation](#documentation)

## Features

| | What it does |
| --- | --- |
| **Chat** | Streams answers, can be stopped and continued, takes images and `.txt`, `.md`, `.pdf`, `.docx` files. Long chats are summarised to fit the context |
| **Agent** | Reads files in a folder you choose, opens and works with pages in the app's browser. Writing files, clicking and typing always ask you first |
| **Code** | Reads and edits code and runs commands in a project folder; you approve every change |
| **Pages from Chrome and Edge** | An extension lets you ask about the page you have open. Read only, and only the page you allow |
| **Web search** | Uses SearXNG on your machine, with DuckDuckGo and Bing as fallbacks. Answers come with sources |
| **Memory** | Picks up things worth remembering from chats and recalls them when needed. Kept in the app's database or an Obsidian vault |
| **Cookbook** | Suggests models that fit your RAM and VRAM, grouped by Vision, Audio, Thinking, Tools and Embedding; downloads, loads and unloads them |
| **Online models** | ChatGPT, OpenAI API, OpenRouter, OpenCode Zen and Ollama cloud, always through the privacy filter |
| **Plugins** | Eleven come with the app; install more from a `.zip`, or write your own in JavaScript |

## Install and run

There is no installer yet; you run it from source on Windows 10 or 11.

### 1. Prerequisites

| You need | For |
| --- | --- |
| [Node.js](https://nodejs.org/) 22.18 or later, [Git](https://git-scm.com/downloads/win) | Interface and scripts |
| [Rust](https://rustup.rs/) (MSVC) and Visual Studio Build Tools with the **Desktop development with C++** workload | Building the app |
| [Strawberry Perl](https://strawberryperl.com/) | Building SQLCipher, which encrypts the database |
| WebView2 Runtime | The app window; included in Windows 11 |
| [Ollama](https://ollama.com/download/windows) | Running models on your machine |

### 2. Get the code and open the app

```powershell
git clone https://github.com/L1m-NguyenHai/Lim-Harness.git
cd Lim-Harness
powershell -NoProfile -ExecutionPolicy Bypass -File .\start.ps1
```

The script checks what is missing, installs dependencies from the lockfiles and opens the app. The first build takes longer because SQLCipher has to be compiled (about 7 more minutes).

The app starts in Vietnamese. To switch, click **English** at the bottom of the sidebar.

| Command | What it does |
| --- | --- |
| `.\check.ps1` | Only checks your setup |
| `.\start.ps1 -Mode Web` | Shows the interface only, without models |
| `.\start.ps1 -Mode Setup` | Only installs dependencies |
| `.\start.ps1 -Mode Build` | Makes a debug build |
| `npm run tauri build -- --no-bundle` | Makes a release build at `src-tauri/target/release/lim-harness.exe` |

Full guide and how to contribute: [docs/getting-started.md](docs/getting-started.md).

## First use

1. Start Ollama, then open **Cookbook → Get models** and download a model that fits your machine.
2. Pick the model in the top bar and send your first message.
3. Go to **Plugins → Install base plugins** to get Roles, Diagrams, Scientific papers, GitHub, Avatar 3D and the Kev decision model.
4. Choose **Chat**, **Agent**, **Code** or a role next to the message box. Agent and Code need you to choose a working folder.
5. For reliable web search, install SearXNG in **Settings → Setup** (needs Git and Python 3.10 or later from python.org).

Agent uses one more small model to understand requests, `granite4:3b` by default (about 2 GB); install it on the same Setup page. **Cookbook → Test room** measures it against other decision models on the same set of requests and lets you switch with one button. It also has a JSON page for asking your own questions; see [docs/agent-web.md](docs/agent-web.md#model-ra-quyết-định).

![Cookbook suggesting models for this machine](docs/images/cookbook.png)

## Privacy

- **Models on your machine:** chats never leave it.
- **Online models:** the whole request goes through a filter. Emails, phone numbers, Vietnamese ID numbers, card and account numbers, addresses, passwords, API keys and more are replaced with labels such as `[EMAIL_1]`, then turned back into the real values on your machine. A new message that contains a password or a key is blocked.
- **You can check:** **See what was sent out** under an answer compares the original with what was sent.
- **Local only:** one switch in **Settings → Outside connections** blocks every outside connection, for both the app and the CLI. The same page lists recent connections.
- **Storage:** chats are encrypted with SQLCipher; the key is kept in Windows Credential Manager. Memories in an Obsidian vault are plain Markdown so that Obsidian can read them.

> **Good to know:** the default filter recognises structured data. **Names of people and organisations, and usernames, are masked only when you turn on NER** in Settings, and NER can still miss some.

In a test on 17 December 2026 with made-up values, none of the 152 requests carrying types the default filter supports leaked a value. The method, the results and the cases that did leak are in [docs/leak-eval.md](docs/leak-eval.md). More on the filter: [docs/privacy.md](docs/privacy.md).

## Plugins

![The Plugins page with the Base and Connections groups](docs/images/plugins.png)

| Group | Plugin | What it does | You need |
| --- | --- | --- | --- |
| Base | **Roles** | Adds Code review (read only), Translator, Tutor and Editor modes | Nothing; a model of 8B or larger works best |
| Base | **Diagrams** | Draws Mermaid diagrams in answers, lets you edit the code and save SVG/PNG, works offline | Nothing |
| Base | **Scientific papers** | Finds papers on Crossref and arXiv, looks up DOIs, makes IEEE/APA/BibTeX citations from the original records | Nothing |
| Base | **GitHub** | Reads repositories, issues, pull requests and CI results; creates issues and comments after you approve | Nothing for public repositories; a token for private ones and for writing. A model of 8B or larger works best |
| Base | **Kev decision model** | A small model on your machine that reads requests for Agent, more accurate and faster than the default one | A 2.7 GB model download |
| Base | **Avatar 3D** | A character whose expression follows the answer | A `.vrm` file |
| Connections | **Jev (online)** | TypeSafe AI's decision model; questions are masked before they are sent | A TypeSafe API key |
| Connections | **Discord** | A two-way bot that reads and sends messages | A bot token |
| Connections | **Slack** | Reads and sends messages in public channels | A Slack app |
| Connections | **Google Drive** | Reads files you pick, creates Markdown files | An OAuth client |
| Connections | **Jira Cloud** | Reads issues, adds comments | An OAuth relay |

Roles, Diagrams, Avatar 3D and the two decision models work only in the desktop app. No plugin installs itself. Plugin code runs in a sandbox: it can only call the addresses it declares and cannot read files on your machine, and tools that write or send something out need your approval.

Write your own plugin:

```powershell
open-harness plugins new notes
open-harness plugins validate .\notes
open-harness plugins pack .\notes
```

Plugin API, panels, roles and the standard for bundled plugins: [docs/plugins.md](docs/plugins.md). Connecting each service: [docs/connections.md](docs/connections.md).

## CLI

The CLI has two modes: **Plan** (read only) and **Build** (edits files and runs tasks after you approve).

```powershell
open-harness                          # open the chat in the current folder
open-harness doctor                   # check connections
open-harness cookbook                 # see your machine and suggested models
open-harness run --model granite4:3b "Summarise this repo's architecture"
open-harness plugins base             # install the base plugins you are missing
open-harness privacy local-only on    # block every outside connection
open-harness mcp                      # let other agents read the memory through MCP
```

Build the CLI's ZIP file:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-cli.ps1
```

Shortcuts, tasks and model providers: [docs/cli.md](docs/cli.md). Using the memory from Claude Code or OpenCode: [docs/mcp.md](docs/mcp.md).

## Architecture

```mermaid
flowchart TD
  UI["Desktop interface<br/>React, TypeScript"] --> APP["Tauri app<br/>src-tauri"]
  CLI["CLI<br/>harness-cli"] --> CORE
  APP --> CORE["harness-core<br/>model providers, Cookbook"]
  APP --> MEM["harness-memory<br/>memory"]
  CLI --> MEM
  APP --> PLUG["harness-plugins<br/>QuickJS sandbox"]
  CLI --> PLUG
  APP --> STORE["harness-store<br/>encrypted database"]
  CLI --> STORE
  CORE --> PRIV["harness-privacy<br/>masking, connection control"]
  PLUG --> PRIV
  CORE --> LOCAL["Ollama on this machine"]
  PRIV --> NET["Online models and outside services"]
```

| Folder | Contents |
| --- | --- |
| `src/` | React interface. Translations are in `src/data/en.json` and `en-core.json` |
| `src-tauri/` | Desktop app: chats, agent and tools, browser, plugin panels |
| `crates/` | Shared Rust code and the CLI |
| `plugins/` | The eleven bundled plugins |
| `extension/` | The Chrome and Edge extension |
| `sdk/plugin/` | Template, TypeScript types and JSON Schema for plugin authors |
| `scripts/`, `tools/` | Scripts for checks, builds and installing SearXNG; Jira's OAuth relay |
| `docs/` | Documentation |

## Development

```powershell
npm ci
npm run tauri dev
```

Each Rust crate has its own lockfile, so test them one at a time:

```powershell
cargo test --manifest-path crates/harness-plugins/Cargo.toml
```

| Check | Command |
| --- | --- |
| Types and interface build | `npm run build` |
| English translations are complete | `npm run test:i18n` |
| Colour contrast | `npm run test:colors` |
| Diagrams plugin and panel bridge | `npm run test:diagram`, `npm run test:panel` |
| The rest | `test:state`, `test:context`, `test:attachment`, `test:thinking`, `test:model-fit`, `test:sent` |

The `src-tauri` tests need `dist/`, so run `npm run build` first. CI runs these checks and every crate's tests on each pull request.

After changing panel code, rebuild the bundled files with `npm run build:diagram` or `npm run build:avatar`.

Work on your own branch, then open a pull request into `main`. Rules for AI agents working in this repo: [AGENTS.md](AGENTS.md).

## Limitations

- Windows only; no installer yet, and builds are not signed.
- Small models can answer wrongly or ignore instructions. The app shows every tool step and warns when an answer has no web source.
- Images cannot be sent to online models, because the filter cannot read them.
- Some sites block automated browsers or ask for a captcha; you have to verify yourself.
- If the key in Windows Credential Manager is lost, so are the saved chats.

## Documentation

These documents are in Vietnamese.

| Topic | File |
| --- | --- |
| Setup and contributing | [getting-started.md](docs/getting-started.md) |
| Desktop app: data, memory, interface | [desktop.md](docs/desktop.md) |
| Agent, browser, SearXNG and troubleshooting | [agent-web.md](docs/agent-web.md) |
| Chrome and Edge extension | [browser-extension.md](docs/browser-extension.md) |
| Privacy filter and leak evaluation | [privacy.md](docs/privacy.md), [leak-eval.md](docs/leak-eval.md) |
| Plugins and connecting services | [plugins.md](docs/plugins.md), [connections.md](docs/connections.md) |
| CLI and MCP | [cli.md](docs/cli.md), [mcp.md](docs/mcp.md) |
| Cookbook and model catalog | [cookbook.md](docs/cookbook.md), [model-catalog.md](docs/model-catalog.md) |
| Memory | [memory-v1.md](docs/memory-v1.md) |
| Model parameters | [inference-panel.md](docs/inference-panel.md) |

## Credits and licence

The interface layout is inspired by Odysseus; Open Harness's code is written separately. The Diagrams plugin bundles [Mermaid](https://github.com/mermaid-js/mermaid) and the Avatar 3D plugin bundles three.js and three-vrm, all under the MIT licence (details are in each package).

Open Harness's code is released under the [MIT licence](LICENSE). It does not cover the models you download: each has its own licence, and the NER model used for masking is for non-commercial use only.
