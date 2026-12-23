# Architecture

```
React (src/)  ──invoke──▶  commands.rs  ──▶  Session trait  ──▶  PostgreSQL
              ◀─Channel──                    (drivers/)
                           store.rs  ──▶  connections.json + system password store
                           ssh.rs    ──▶  tunnel and host key verification
                           guard.rs  ──▶  destructive statement detection
```

The interface never talks to a database and never receives a stored password.

## Frontend

| Path | Role |
|---|---|
| `src/ipc` | the only calls to Rust, and their types |
| `src/app/store.ts` | application state (Zustand) |
| `src/features/connections` | welcome, connection form, delete dialog |
| `src/features/tree` | object browser, loaded one level at a time |
| `src/features/editor` | tabs and the CodeMirror editor |
| `src/features/results` | run state, virtualized grid, confirmation |
| `src/theme` | CSS variables generated from `tokens.json` |
| `src/i18n` | translations keyed by the English text |

## Backend

`Session` in `src-tauri/src/drivers/mod.rs` is what an engine implements. There is one live
session per connection; picking another database replaces it, only if the new one opens.

The PostgreSQL session keeps:

- **one query client** for the editor, so transactions and settings last between runs;
- **one catalog client per database**, so browsing does not wait for a running query.

## Running a query

1. `run_query` analyzes the script. If it destroys data and was not confirmed, it returns
   `needsConfirmation` and runs nothing.
2. The script is sent with the simple query protocol, so every value arrives as text.
3. Columns and rows go to the interface in blocks through a Tauri channel.
4. Rows past the limit are read and discarded. Cancelling instead would roll back writes.
5. `cancel_query` uses a PostgreSQL cancel token, which works while the client is busy.

A lost query client is not reopened silently, because an open transaction would be lost
without the user knowing.

## Safety limits

`guard.rs` warns about mistakes: it cannot see inside functions or `DO` blocks. Read-only
sessions set `default_transaction_read_only`, which a script can turn off. Only the database
user's permissions are a real guarantee.

## TLS

`Prefer` and `Require` encrypt without checking the certificate, as libpq does.
`Verify full` checks it with the operating system's trust store.

## SSH tunnel

`ssh.rs` opens one SSH connection per session. Every database connection, including the one
that cancels a query, is a `direct-tcpip` channel handed to the driver as its socket, so no
local port is opened. TLS still checks the certificate against the database's host name. The
tunnel closes when the session is dropped.

## Adding an engine

1. Implement `Session` in `src-tauri/src/drivers/`.
2. Add the engine to the profile and choose the implementation in `commands.rs`, which today
   creates `PgSession` directly.
3. Review `guard.rs`, which parses the PostgreSQL dialect.
4. Enable the engine in `ConnectionForm.tsx` and the editor dialect in `SqlEditor.tsx`.
5. Add tests against a real server in `dev/docker-compose.yml`.
