# Contributing

## Set up

You need Node 24, stable Rust, Docker and the
[Tauri system dependencies](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
npm install
docker compose -f dev/docker-compose.yml up -d
npm run tauri dev
```

Sample connection: host `localhost`, port `55432`, database `shop_dev`, user and password `teiu`.
The seed runs only when the database is created; after changing `dev/seed.sql`, recreate it with
`docker compose -f dev/docker-compose.yml down -v`.

## Workflow

1. Branch from `development`: `feat/…`, `fix/…` or `chore/…`.
2. Make the change, with tests.
3. Run the checks:

   ```sh
   npm test && npm run build
   cd src-tauri && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
   ```

4. Note user-visible changes under *Unreleased* in [CHANGELOG.md](CHANGELOG.md) and update
   [TASKS.md](TASKS.md).
5. Open a pull request against `development`. CI must pass.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/), for example
`feat: add query history` or `fix(tree): refresh after a rename`. No attribution trailers.

## Conventions

The rules in [AGENTS.md](AGENTS.md) apply to everyone, not only to agents.
