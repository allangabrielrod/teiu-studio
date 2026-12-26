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

## Releases

Pushing a `v*` tag on `master` builds the installers and creates a draft release. Publish it as
a **full release, not a pre-release**: the app looks for updates in the newest full release.

Updates are signed with a key that only the maintainer holds. Create it once:

```sh
npm run tauri signer generate -- -w ~/.tauri/teiu-studio.key
```

Choose a password when asked. Put the content of `~/.tauri/teiu-studio.key.pub` in
`plugins.updater.pubkey` of `src-tauri/tauri.conf.json`, and add two repository secrets:

```sh
gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.tauri/teiu-studio.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD   # asks for the password
```

Keep a backup of the key and its password. Without them no installed copy can be updated
again. A local `npm run tauri build` needs `TAURI_SIGNING_PRIVATE_KEY` too, or
`--config '{"bundle":{"createUpdaterArtifacts":false}}'`.

To try an update from end to end on macOS, with a throwaway key and without publishing:

```sh
sh dev/try-update.sh
```

## Commits

[Conventional Commits](https://www.conventionalcommits.org/), for example
`feat: add query history` or `fix(tree): refresh after a rename`. No attribution trailers.

## Conventions

The rules in [AGENTS.md](AGENTS.md) apply to everyone, not only to agents.
