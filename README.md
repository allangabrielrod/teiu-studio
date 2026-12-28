<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/logo-light.svg">
    <img src="docs/logo.svg" alt="Teiú Studio: a pixel-art tegu lizard blinking next to the words connect, query, manage" width="540">
  </picture>
</p>

# Teiú Studio

[teiu.studio](https://teiu.studio)

[![CI](https://github.com/allangabrielrod/teiu-studio/actions/workflows/ci.yml/badge.svg)](https://github.com/allangabrielrod/teiu-studio/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-A3DF72.svg)](LICENSE.md)

A desktop tool to connect, query and manage databases, built with Tauri 2, Rust and React. The *teiu* (tegu lizard) keeps you company while queries run.

Teiú Studio supports **PostgreSQL** and, in part, **MySQL**, **SQL Server**, **Oracle**, **MongoDB**, **Redis** and **Cassandra** (see the specification on [MySQL](SPEC.md#mysql), [SQL Server](SPEC.md#sql-server), [Oracle](SPEC.md#oracle), [MongoDB](SPEC.md#mongodb), [Redis](SPEC.md#keys-redis) and [Cassandra](SPEC.md#cassandra)). Connections stay on your computer and passwords go to the system password store. No account is needed.

> **This is an early version, tested by hand and automated tests on macOS only.** Read-only mode uses the database's read-only session or transaction where there is one, and elsewhere the app only sends statements that read. It is not a permission system: for a real guarantee, connect with a database user that cannot write.

[Features](#features) · [Install](#install) · [Requirements](#requirements) · [Install the tools](#install-the-tools) · [Run](#run) · [First use](#first-use) · [Development](#development)

## Features

- Saved connections for development, staging and production, optionally through an SSH tunnel
- MongoDB documents: filter, sort and projection, view as tree, JSON or table, add, edit and delete; structure and indexes, explain, profiler, import, export and backup
- Object browser and database selector
- SQL editor with tabs, completion, formatting, run and cancel
- Result grid with every row of a result, with export to CSV, JSON or SQL
- Saved queries, query history and command search
- Query plans, a profiler, and an ER diagram of each schema
- Table editor and table structure; import of CSV, JSON and SQL files
- Users, groups and table privileges on PostgreSQL, MySQL, SQL Server and Oracle
- Backup and restore, also scheduled, with `pg_dump` and `pg_restore`, and a PostgreSQL SQL dump
- Confirmation before destructive statements, and production read-only until you enable writing
- AI access over MCP: each assistant gets only the databases and tools you allow, asking you or not as you choose, with an activity log ([details](SPEC.md#ai-access-mcp))
- Fifteen themes, in English, Português, Español, 简体中文, 日本語, Deutsch, Italiano, Français, 한국어, Nederlands, עברית or Русский

See [TASKS.md](TASKS.md) for what is next.

## Install

On macOS and Linux, this installs the newest release and checks its checksum:

```sh
curl -fsSL https://teiu.studio/install.sh | sh
```

On Linux it installs the `.deb` or `.rpm` with `sudo`, or else the AppImage. A download made this way is not quarantined by macOS, so the app opens without the warning described below.

On Windows, in PowerShell, this does the same for your user, without the SmartScreen warning:

```powershell
irm https://teiu.studio/install.ps1 | iex
```

Or download the installer for your system from the [releases](https://github.com/allangabrielrod/teiu-studio/releases) page: `arm64` for Apple silicon and other ARM computers, `x64` for the rest.

| System | Files |
|---|---|
| macOS | `.dmg` |
| Windows | `.exe` or `.msi` |
| Linux | `.AppImage`, `.deb` or `.rpm` |

The installers are not signed with a developer certificate, so the first opening is blocked:

- **macOS:** open the app once, then allow it in *System Settings → Privacy & Security → Open Anyway*.
- **Windows:** in the SmartScreen warning, choose *More info → Run anyway*.
- **Linux:** make the AppImage executable with `chmod +x`.

`SHA256SUMS`, in the same release, lets you check a download. Backup and restore of PostgreSQL and MySQL use their client tools (`pg_dump` and `pg_restore`, `mysqldump` and `mysql`); if they are missing, the app offers to download them.

### Updates

The app looks for a newer version at launch and once a day by reading one file from GitHub, and shows a button when there is one. It never installs or restarts without you asking. **Settings › Updates** turns the check off. Versions up to 0.5.0 cannot update themselves: install the next one by hand.

## Skill for AI assistants

[`skills/teiu-studio`](skills/teiu-studio/SKILL.md) is an [Agent Skill](https://agentskills.io) that teaches an assistant to use the app's [AI access](SPEC.md#ai-access-mcp): which tool to use, what each database can do and what a refusal means. It holds no token; [connect the assistant](skills/teiu-studio/references/setup.md) first.

One command installs it for the assistants found on your computer, Claude Code, Codex, Cursor and OpenCode among them. It uses the [`skills`](https://github.com/vercel-labs/skills) tool and needs [Node.js](https://nodejs.org/):

```sh
npx skills add allangabrielrod/teiu-studio --skill teiu-studio -g -y
```

In Claude Code it can be installed as a plugin instead:

```sh
claude plugin marketplace add allangabrielrod/teiu-studio
claude plugin install teiu-studio@teiu-studio
```

Without Node.js, copy the `skills/teiu-studio` folder to `~/.agents/skills/` (Codex, Cursor and OpenCode) or `~/.claude/skills/` (Claude Code).

## Requirements

A server to connect to. The oldest supported versions are PostgreSQL 15, MySQL 8.4, SQL Server 2017, Oracle 19c, MongoDB 7.0, Redis 6.2 and Cassandra 4.0; older ones connect with a warning, and MariaDB is not supported. Not every version was tried: see [server versions](SPEC.md#server-versions).

On macOS the app needs 10.15 (Catalina) or later. To build the app from source: [Node.js](https://nodejs.org/) 24, [Rust](https://rustup.rs/) (stable) and the Tauri system libraries. [Docker](https://www.docker.com/) is only needed for the sample database and the tests.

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

The same command also starts a MySQL with the same database, user and password, on port `53306`.

It also starts a Redis on port `56379`, with password `teiu` (and an ACL user `teiu` with the same one), seeded with sample keys each time it starts. `cargo test` skips the Redis tests when it is not running, except on CI.

For the Sentinel and Cluster modes it starts a master on port `56380` with its Sentinel on `56381` (master name `mymaster`), and a cluster of three nodes on ports `56390` to `56392`, all with password `teiu` (none for the Sentinel).

It also starts a SQL Server 2022 on port `51433`, with the same database, user and password. Choose **Trust server certificate**, since its certificate is its own. Without that server its tests are skipped, unless `CI` is set. The image exists for x86-64 only and does not start under QEMU emulation, such as on a default Apple Silicon Docker setup. Rosetta emulation may run it; that has not been tried.

It also starts an Oracle Database 23ai Free on port `51521`: service name `FREEPDB1`, user and password `teiu`, SSL off. It takes about 2 GB of memory and a few minutes to be ready.

And a Cassandra 5 on port `59042`, with keyspace `events`, user and password `teiu` and local datacenter `datacenter1`. It takes about a minute to start.

## First use

1. **Add a connection:** choose *New connection* and fill in the server, database and user.
2. **Pick the environment:** *Production* opens read-only and asks you to type the connection name before destructive statements.
3. **Test and save:** *Save and connect* stores the password in the macOS Keychain, Windows Credential Manager or the Linux keyring.
4. **Run a query:** write it in the editor and press `⌘ Enter` (macOS) or `Ctrl Enter`. With text selected, only the selection runs.

The theme and language are in Settings.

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
