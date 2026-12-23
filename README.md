# teiu-studio

A desktop tool to connect, query and manage databases. Built with Tauri 2, Rust and React.

This first version supports **PostgreSQL**: saved connections, object browser, SQL editor with
run and cancel, a database selector, a result grid, confirmation of destructive statements and read-only production
sessions. The interface is in English (en-US) by default.

## Run it

Needs Node 24, Rust (stable) and, on macOS, the Xcode Command Line Tools.

```sh
npm install
docker compose -f dev/docker-compose.yml up -d   # sample database
npm run tauri dev
```

Sample connection: host `localhost`, port `55432`, database `shop_dev`, user and password `teiu`.

## Test

```sh
npm test
npm run build
cd src-tauri && cargo test   # needs the sample database
```

## Layout

| Path | What is there |
|---|---|
| `src/app`, `src/features` | React interface |
| `src/ipc` | the only code that calls Rust |
| `src/theme`, `src/i18n`, `src/assets` | tokens, catalogs and art from the design system |
| `src-tauri/src/drivers` | the `Session` trait and the PostgreSQL implementation |
| `src-tauri/src/guard.rs` | detection of destructive statements |
| `src-tauri/src/store.rs` | connection file; passwords go to the system password store |

## Known limits

- Read-only mode guards against mistakes; a script can turn it off. For a real guarantee,
  connect with a database user that cannot write.
- Each result shows up to 1,000 rows. The server still sends the rest, which is read and
  discarded, so very large selects take a while.
- The editor runs on the database picked at the top, not on the one selected in the tree.
- No SSH tunnel yet.

## Docs

- [CONTRIBUTING.md](CONTRIBUTING.md) — setup and workflow
- [docs/architecture.md](docs/architecture.md) — how the parts connect
- [TASKS.md](TASKS.md) — progress
- [CHANGELOG.md](CHANGELOG.md)
- [AGENTS.md](AGENTS.md) — instructions for coding agents

## License

[MIT](LICENSE.md)
