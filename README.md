<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/logo-light.svg">
    <img src="docs/logo.svg" alt="teiu studio: a pixel-art tegu lizard blinking next to the words connect, query, manage" width="540">
  </picture>
</p>

# teiu studio

[![CI](https://github.com/allangabrielrod/teiu-studio/actions/workflows/ci.yml/badge.svg)](https://github.com/allangabrielrod/teiu-studio/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-A3DF72.svg)](LICENSE.md)

A desktop tool to connect, query and manage databases, built with Tauri 2, Rust and React. The *teiu* (tegu lizard) keeps you company while queries run.

This first version supports **PostgreSQL**. Connections stay on your computer and passwords go to the system password store. No account is needed.

> **This is an early version, tested by hand and automated tests on macOS only.** Read-only mode guards against mistakes, not against a determined script: for a real guarantee, connect with a database user that cannot write.

[Features](#features) · [Requirements](#requirements) · [Install the tools](#install-the-tools) · [Run](#run) · [First use](#first-use) · [Development](#development)

## Features

- Saved connections for development, staging and production
- Object browser: databases, schemas, tables, columns, indexes, triggers and more
- SQL editor with tabs and completion, run and cancel
- Database selector to switch databases on the same server
- Result grid with up to 1,000 rows per result
- Confirmation before `DELETE` or `UPDATE` without `WHERE`, `DROP` and `TRUNCATE`
- Production connections open read-only until you enable writing
- Fifteen themes, in English, Português, Español or 简体中文

Saved queries, history, query plans, diagrams, import and export, other databases and AI access are planned: see [TASKS.md](TASKS.md).

## Requirements

A PostgreSQL server to connect to, and, to build the app: [Node.js](https://nodejs.org/) 24, [Rust](https://rustup.rs/) (stable) and the Tauri system libraries. [Docker](https://www.docker.com/) is only needed for the sample database and the tests.

There are no installers yet, so the app is built from source.

## Install the tools

<details>
<summary><b>macOS</b></summary>

```sh
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then install Node.js 24 from [nodejs.org](https://nodejs.org/) or with your version manager.

</details>

<details>
<summary><b>Linux</b></summary>

On Debian and Ubuntu:

```sh
sudo apt update
sudo apt install build-essential curl file libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then install Node.js 24. Passwords need a running keyring service, such as GNOME Keyring or KWallet. For other distributions, see the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

</details>

<details>
<summary><b>Windows</b></summary>

1. Install the [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with *Desktop development with C++*.
2. Install [Rust](https://rustup.rs/) and [Node.js](https://nodejs.org/) 24.
3. WebView2 comes with Windows 11; on older versions, install the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/).

If the build asks for NASM, set the `AWS_LC_SYS_PREBUILT_NASM` environment variable to `1`.

</details>

## Run

```sh
npm install
npm run tauri dev
```

The first build takes a few minutes. To build the app instead of running it, use `npm run tauri build`.

To try it without a database of your own, start the sample one:

```sh
docker compose -f dev/docker-compose.yml up -d
```

| Field | Value |
|---|---|
| Host | `localhost` |
| Port | `55432` |
| Database | `shop_dev` |
| User and password | `teiu` |

## First use

1. **Add a connection:** choose *New connection* and fill in the server, database and user.
2. **Pick the environment:** *Production* opens read-only and asks you to type the connection name before destructive statements.
3. **Test and save:** *Save and connect* stores the password in the macOS Keychain, Windows Credential Manager or the Linux keyring.
4. **Run a query:** write it in the editor and press `⌘ Enter` (macOS) or `Ctrl Enter`. With text selected, only the selection runs.

The theme and language are in the status bar. SSH tunnels are not supported yet: open one yourself and connect to `localhost`.

## Development

```sh
npm test                 # frontend tests
npm run build            # type-check and bundle
cd src-tauri && cargo test   # Rust tests, need the sample database
```

CI runs on pull requests to `development` and `master`: frontend tests and type-check, `fmt`, `clippy` and Rust tests against PostgreSQL, and builds on Linux, macOS and Windows.

| Path | Contents |
|---|---|
| `src/app/`, `src/features/` | React interface. |
| `src/ipc/` | The only code that calls Rust. |
| `src/theme/`, `src/i18n/`, `src/assets/` | Tokens, translations and art from the design system. |
| `src-tauri/src/drivers/` | The `Session` trait and the PostgreSQL implementation. |
| `src-tauri/src/guard.rs` | Detection of destructive statements. |
| `src-tauri/src/store.rs` | Connection file and password store. |
| `dev/` | Sample database. |

See [SPEC.md](SPEC.md) for what the app is meant to do, [CONTRIBUTING.md](CONTRIBUTING.md) for the workflow, [docs/architecture.md](docs/architecture.md) for how the parts connect, [AGENTS.md](AGENTS.md) for coding agents and [CHANGELOG.md](CHANGELOG.md) for changes.

## License

MIT, see [LICENSE.md](LICENSE.md). Fonts and libraries keep their own licenses.
