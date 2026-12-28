# AGENTS.md

Instructions for coding agents working on Teiú Studio, a desktop database client built with
Tauri 2, Rust and React. [SPEC.md](SPEC.md) says what each screen does; keep its status marks
current. Read [docs/architecture.md](docs/architecture.md) before changing how
the parts connect, and [TASKS.md](TASKS.md) to see what is done and what is next.

## Commands

```sh
npm install
docker compose -f dev/docker-compose.yml up -d   # sample database, port 55432
npm run tauri dev                                # run the app
npm test                                         # frontend tests
npm run build                                    # type-check and bundle
cd src-tauri && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```

`cargo test` needs the sample database.

## Rules

- **Language:** code, comments, docs and commit messages are in English. The interface's
  source and default language is en-US.
- **Interface text** goes through `t()`, keyed by the English string. Add missing translations
  to every file of `src/i18n/app/`; the files in `src/i18n/locales/` come from the design system.
- **IPC:** only `src/ipc` calls `invoke`. Keep its types in step with `src-tauri/src`.
- **Secrets:** passwords live only in the system password store. Never write them to files,
  logs or error messages, and never send a stored password to the interface.
- **Data safety:** do not weaken the confirmation of destructive statements or the read-only
  default for production. A change there needs tests.
- **Styling:** colors come from the theme tokens (`--bg`, `--text`, `--accent`…), never
  literals. `src/theme/design.css` mirrors the design; app rules go in `src/theme/app.css`.
- **Design:** the screens and the design system are the reference for layout and wording.
- **Scope:** features of later phases stay disabled in the interface until they work.

## Tests

- **One behavior per test.** A test has a single reason to fail, and its name says which
  behavior it checks. Several assertions are fine only when they describe that one behavior.
  Cases that differ in behavior become separate tests.
- **Arrange, Act, Assert (AAA).** Write the three blocks in this order, separated by a blank
  line and marked with `// Arrange`, `// Act` and `// Assert`. Omit Arrange when there is
  nothing to set up. Do not act again after asserting.

```ts
it("keeps the current database when the new one cannot be opened", async () => {
  // Arrange
  connect.mockRejectedValue("denied");

  // Act
  await useApp.getState().useDatabase("other");

  // Assert
  expect(useApp.getState().databases).toEqual({});
});
```

## Git

- Branch from `development` and open pull requests against it.
- Use [Conventional Commits](https://www.conventionalcommits.org/) with no `Co-Authored-By`
  or other attribution trailer.

## Before you finish

1. Run the frontend and Rust checks above.
2. Update [CHANGELOG.md](CHANGELOG.md) for changes a user would notice.
3. Update [TASKS.md](TASKS.md).
4. Say what you could not verify.
