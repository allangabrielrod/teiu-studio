# Architecture

```
React (src/)  ──invoke──▶  commands.rs  ──▶  Session trait  ──▶  PostgreSQL, MySQL, SQL Server, Oracle, Redis, Cassandra
              ◀─Channel──                    (drivers/)
                           store.rs  ──▶  connections.json + system password store
assistant ──stdio──▶  mcp/ ──▶ Session trait (read-only); mcp/bridge.rs asks the running app
                           ssh.rs    ──▶  tunnel and host key verification
                           history.rs ─▶  history.json (passwords removed by redact.rs)
                           saved.rs ───▶  saved_queries.json, saved_folders.json
                           guard.rs  ──▶  destructive statement detection
                           mysql_script.rs ─▶ MySQL statements and what may run read-only
                           tsql.rs ───▶  T-SQL batches, read-only check and risks
                           oraclesql.rs ▶ Oracle statements, read-only check and risks
                           cql.rs ────▶  CQL statements, read-only check and risks
                           export.rs ──▶  CSV, JSON and SQL files
                           import.rs ◀──  CSV, JSON and SQL files
                           backup.rs ──▶  pg_dump, pg_restore, mysqldump, mysql, backups.json; SQL Server's BACKUP
```

The interface never talks to a database and never receives a stored password.

## Frontend

| Path | Role |
|---|---|
| `src/ipc` | the only calls to Rust, and their types |
| `src/app/store.ts` | application state (Zustand) |
| `src/features/connections` | welcome, connection form, delete dialog |
| `src/features/home` | home screen, from local data only; time of last use of connections |
| `src/features/tree` | object browser, loaded one level at a time; remembers open nodes and picked databases |
| `src/features/objects` | object tabs, the object menu's actions and the drop confirmation |
| `src/features/editor` | tabs and the CodeMirror editor |
| `src/features/code` | read-only highlighted code, with the editor's grammars |
| `src/features/settings` | settings screen, locally stored preferences and the editor font; `fonts.rs` lists installed fonts |
| `src/features/integration` | Linux first run screen and its Settings section; `system_integration.rs` writes the user's XDG folders |
| `src/features/results` | run state, virtualized grid, confirmation |
| `src/features/plan` | query planner: plan steps and index suggestion |
| `src/features/profiler` | profiler screen and Profile tab: figures from statistics snapshots |
| `src/features/history` | history screen and History tab |
| `src/features/saved` | saved queries screen, preview and save dialog |
| `src/features/diagram` | ER diagram: layout, screen and PNG drawing |
| `src/features/backup` | backup and restore screen |
| `src/features/table` | table editor: loaded rows, pending edits and review |
| `src/theme` | CSS variables generated from `tokens.json`; mascot art |
| `src/i18n` | translations keyed by the English text |

### Translating errors

A `DbError` message written by the app is an English template: values go in `args` through
`DbError::arg`, never in `format!`, and `errorMessage` in `src/app/errors.ts` translates it.
An app-written `detail` uses `detail_args` the same way. Server text has no arguments and is
shown as it came.

`src/i18n/coverage.test.ts` reads the sources of both sides and fails on a `t()` key, a text in
the markup or a sentence without translations. It recognizes a sentence by its capital first
letter (or a placeholder or tool name), so a single word in a table or a message that starts
in lowercase can slip past it.

### Loading

Startup reads one script plus the mascot drawings of the theme in use. Each screen in
`app/screens.tsx` is a `React.lazy` chunk, read the first time it is shown, and with it what
only screens use, such as CodeMirror. A module imported by the shell must not import a screen.

Each mascot drawing is a chunk too. `loadArt` reads a theme's drawings before the first frame
and before `setTheme` switches to it; Settings reads every mascot for its theme cards.

The chunks ship inside the app and are covered by `default-src 'self'` in the content security
policy. Vite's modulepreload polyfill is off because it uses `fetch`, which the policy refuses.

## Backend

`Session` in `src-tauri/src/drivers/mod.rs` is what an engine implements. There is one live
session per connection; picking another database replaces it, only if the new one opens.

The PostgreSQL session keeps:

- **one query client** for the editor, so transactions and settings last between runs;
- **one catalog client per database**, so browsing does not wait for a running query.

The table editor opens a new session for each read and each apply, so it never joins a
transaction left open in the editor. Adding a column in the structure view does the same;
reading the structure uses the catalog client.

## Users and permissions

`Session::roles` gives the `RoleStore` of an engine that manages them (`drivers/roles.rs`);
`role_commands.rs` is what the screen calls. `drivers/postgres_roles.rs` implements it for
PostgreSQL. `drivers/roles_admin.rs` implements it for the others: it keeps the review, plans
the statements, protects the connection's own account, checks versions and runs, while
`mysql_roles.rs`, `sqlserver_roles.rs` and `oracle_roles.rs` read their accounts and write
their statements. What differs on screen is in `features/users/dialect.ts`.
The interface sends edits, never SQL. `preview` writes the statements, keeps them in the
session and returns them with passwords masked and a token; `apply` takes the token. It runs
on a session of its own, in one transaction: it first compares the versions of the roles and
tables with the ones loaded, then runs the statements, then reads the server again, because
`GRANT` and `REVOKE` only warn when they cannot do what they say.

SQL Server runs in one transaction too, and there the catalog is not read again after a
deadlock, which would have ended it. MySQL and Oracle commit each statement: a failure says how
many ran, the same review cannot run again, and the screen reads the server again. Their
statements carry the password itself, so a statement keeps a masked copy for everything shown
or recorded, and only the server's error code survives a failure of one.

## Documents

A MongoDB session is not SQL: `Session::documents` gives its `DocumentStore`
(`drivers/documents.rs`), and `document_commands.rs` is what the documents screen calls. The
SQL operations of the session refuse without sending anything. `mongo_insight.rs` (explain,
sampled fields, indexes), `mongo_profile.rs` (`system.profile`) and `mongo_transfer.rs`
(import, and the reads of an export) hold the rest of it. A find is kept in the history and in
saved queries as the text `FindQuery::text` writes and `features/documents/find.ts` reads. Documents travel as extended
JSON text written by the app, which keeps field order and types; a write sends back the text
as found, and the server matches the whole stored document against it.

The driver takes no stream, so `socks.rs` gives it a SOCKS5 port that leads through the SSH
tunnel, behind a password made for the session.

## Running a query

1. `run_query` analyzes the script. If it destroys data and was not confirmed, it returns
   `needsConfirmation` and runs nothing.
2. The script is sent with the simple query protocol, so every value arrives as text.
3. Columns and rows go to the interface in blocks through a Tauri channel.
4. Rows past the limit are read and discarded. Cancelling instead would roll back writes.
5. The run is recorded in the history. `json_file.rs` reads and writes such local lists.
   `explain_query`, `apply_changes` and `add_column` are recorded too: the driver hands the
   script to a `ScriptSink` just before sending it, so a refused one leaves no entry.
6. `cancel_query` uses a PostgreSQL cancel token, which works while the client is busy.

The query timeout is a `statement_timeout` set on the query client only while it is outside a
transaction, which `pg_stat_activity` tells from a catalog client. The same check keeps
`disconnect_if_idle` from closing a session with an open transaction; `src/app/idle.ts`
decides when to ask.

A lost query client is not reopened silently, because an open transaction would be lost
without the user knowing.

## Explaining a query

`explain_query` executes the statement through `EXPLAIN ANALYZE`, so it shares the
confirmation of `run_query`. It refuses a script with more than one statement and, unlike
Run, prepares the statement: the server then accepts a single command, even if the parser
here and the server's disagree. The statement runs in a transaction, or a savepoint inside
the user's own, that is always rolled back. The plan reaches the interface as PostgreSQL's JSON.

## Profiling

`profile_snapshot` reads the cumulative counters of `pg_stat_statements` on the catalog client,
leaving out its own statements. The interface derives per-minute figures from the difference
between two snapshots, and a recorded session is the difference between the ones taken at
Record and at Stop.

`mysql_profile.rs` does the same from `events_statements_summary_by_digest`, leaving out its own
statements by an alias, since the server drops comments from a digest.

## Exporting

`export_data` opens the save dialog itself, so the interface never chooses a path. Rows of a
query result come from the interface. A table is read by `read_table` on a session of its
own, inside `BEGIN READ ONLY`. The file is written under a temporary name and renamed when
complete.

SQL inserts of a MySQL table come from `read_table_for_inserts`, which also says which columns
are binary; for a query result the interface learns that from the run and sends it back.

`export_diagram` does the same for the ER diagram: the interface draws the PNG on a canvas and
sends its bytes, and Rust asks where to write them.

## Opening SQL files

`sql_files.rs` is the only reader of `.sql` files. A path comes from the system (arguments, the
single-instance plugin on Windows and Linux, `RunEvent::Opened` on macOS), from a drop or from
the dialog; the system's and the drop's wait there until the interface takes them, which covers
a cold start. The interface receives contents and never names a path, except one already in
`recent_files.json`. It decides whether a drop opens tabs: not while a screen imports files.

## Windows installer

`src-tauri/tauri.windows.conf.json` points the NSIS bundler at `windows/installer.nsi`, Tauri's
template with changes marked `; Teiu:`. `integration.nsh` holds the registry entries,
`pages.nsh` the added pages and `strings.nsh` their texts. The uninstaller does not delete data
itself: it runs `teiu-studio purge-app-data` (`uninstall.rs`), which knows where the passwords
are and does not follow links.

## Importing

The interface never names a path: `choose_import_file` opens the dialog, and dropped files are
handled by the window event in `lib.rs`. Both give the interface a token and the file name.
`import.rs` reads the file into rows or statements, and `Session::import` runs them in one
transaction on a session of its own, which refuses to start on a session that cannot write.

Each statement of a script is sent with the extended protocol, which accepts one command, so
a script cannot slip a `COMMIT` past the splitter in `import.rs`. Destructive statements are
found by `guard.rs`; the text that was confirmed is the text that runs.

MySQL (`drivers/mysql_import.rs`) cannot promise all or nothing. `irreversible` names the
statements a rollback would not undo (anything not known to only write rows or set the
session, and writes to tables without transactions), and they are confirmed first. Statements
are prepared, which takes one command each, except those the server cannot prepare. After a
failure the server's transaction state says what had already been committed, and the error is
marked `partial`. Rows of CSV and JSON are refused for a table that cannot roll back.

## Backup and restore

`backup.rs` runs the user's `pg_dump` and `pg_restore` without a shell. Archives go through
their standard output and input, so the tools get no file paths and an encrypted backup is
never on disk in the clear. The database password is given in `PGPASSWORD`, which only the
same user can read, unlike arguments; a password file would put it on disk. Inherited `PG*`
variables are removed, so they cannot redirect the connection.

The tools connect on their own, not through the app's session, so `restore` checks that the
session can write and that a replacement was confirmed.

`backup/mysql.rs` does the same with `mysqldump` and `mysql`, which write and read plain SQL.
The password goes in an option file of a folder only the user can enter, as MySQL's
documentation advises over `MYSQL_PWD`; it is removed when the tool first answers, and what a
killed run left is swept at startup. No other option file is read. The client runs in binary
mode with `system` and its commands off, and `backup/mysql/check.rs` reads the whole file
first, refusing what reaches another database. `cargo test` uses `dev/mysql-tools`.

SQL Server needs no tool: `backup/mssql.rs` asks `Session::server_backups`, which
`drivers/sqlserver_backup.rs` answers with `BACKUP` and `RESTORE` on a connection to `master`.
Paths are the server's, so nothing here reads or removes a file, and the interface may name one
(`RestoreSource::Server`), which is refused for other engines.

`backup/sql_dump.rs` writes the SQL dump: `pg_dump --format=plain`, once, or once for each
section on an exported snapshot (`Session::export_snapshot`) when some table has rows but no
structure. The app writes the header, with `CREATE DATABASE` and `CREATE SCHEMA`.

### Downloaded tools

`backup/download.rs` is the app's one outgoing connection besides the databases and SSH: a
`GET`, when the user asks, of an archive listed in `backup/download/packages.rs`, over HTTPS
only, following redirects only between `github.com`, GitHub's download hosts and
`cdn.mysql.com`. The interface names a package, never an address. The archive is hashed as it
is saved and nothing is unpacked unless size and SHA-256 match. Only the tools, their libraries
and licences are unpacked, into a temporary folder renamed into place when complete; entries
and links that could lead elsewhere are refused.

What running them rests on: the pinned hash, and whoever built the archive when it was pinned.
MySQL's hashes are of archives whose OpenPGP signature was verified against Oracle's release
key, `BCA4 3417 C3B4 85DD 128E C6D4 B7B3 B788 A8D3 785C`. PostgreSQL's are the digests GitHub
publishes for the releases of `theseus-rs/postgresql-binaries`, a third party whose builds are
not signed by the PostgreSQL project. The files are not hashed again once unpacked: whoever can
write to the user's folders can replace them, as they can the app's settings.

To change a version, verify the new archive the same way, then update the table.

Tools are searched in the computer's folders and then the downloads; `find` puts every
installed tool before any downloaded one.

Schedules are kept in `backup_schedules.json`. The interface checks every minute whether one
is due, since it knows the local time, and asks `run_scheduled_backup`, which opens a session
of its own with the stored password. Retention happens in `backup/schedule.rs` and removes
only files that `backups.json` lists as scheduled and whose size is still the one written.

`backup/mongo.rs` does the same with `mongodump` and `mongorestore`, which write and read an
archive of one database. The secret goes in a `--config` file in the same kind of private
folder. The archive is parsed to its end before a restore, which renames its one database into
the chosen one. The tools take no proxy, so a tunneled session gives them a plain forward, only
for one host without TLS. `cargo test` uses `dev/mongo-tools`.

`cargo test` runs the tools of the sample database's container through `dev/pg-tools`, so no
client has to be installed and its version matches the server. For a tunneled connection the
tool must reach a port on this computer's loopback address: on Linux it runs in a container on
the host's network, elsewhere in the sample database's container through
`host.docker.internal`.

## Safety limits

`guard.rs` warns about mistakes: it cannot see inside functions or `DO` blocks. A read-only
session runs each script between `BEGIN READ ONLY; SELECT 1` and `COMMIT`: after that query
the server refuses to make the transaction writable, and the script's own transaction
commands are refused before it is sent. Only the database user's permissions are a real
guarantee.

## TLS

`Prefer` and `Require` encrypt without checking the certificate, as libpq does.
`Verify full` checks it with the operating system's trust store.

## SSH tunnel

`ssh.rs` opens one SSH connection per session. Every database connection, including the one
that cancels a query, is a `direct-tcpip` channel handed to the driver as its socket, so no
local port is opened. TLS still checks the certificate against the database's host name. The
tunnel closes when the session is dropped.

The client tools open connections of their own, so backup and restore ask the
session for a `Forward`: a listener on a random port of 127.0.0.1 that carries each connection
over a channel of the session's SSH connection, with the host key and sign-in already checked.
It is created just before the tool starts and dropped, with its connections, after the tool
ends, fails or is cancelled. The tool gets `--host` with the database's name, which libpq
checks the certificate against, and `PGHOSTADDR` and `--port` with the local end. A tunneled
profile without a forward is refused, never connected to directly. The port is open to every
user of the computer while it lasts; only the database's authentication protects it. A
scheduled backup opens its own session from the stored secrets, and an unknown host key fails
it, since nobody is there to confirm one.

The session signs in with a key file, `ssh-agent` or a password. Nothing secret is sent before
the host key is accepted. The host is checked against the `known_hosts` files: a recorded key
decides alone, and only for a host without one are certificates requested, if a
`@cert-authority` line matches it. russh checks that the server holds the certified key and
leaves the certificate itself (authority, signature, validity, principals, critical options)
to `ssh.rs`. The key passphrase and the SSH password are separate entries of the password
store, so one is never sent as the other.

## MySQL

`drivers/mysql.rs` uses `mysql_async` with rustls. It keeps one editor connection and one
catalog connection, made read-only, and opens another to cancel (`KILL QUERY`), which is also
how the query timeout stops a statement: `max_execution_time` covers only `SELECT`.

`mysql_script.rs` splits a script, `DELIMITER` included, for both the driver and `guard.rs`,
and the statements are sent one at a time over the text protocol. The protocol always allows
several statements in one query, so a read-only run does not trust the split: it has the server
`PREPARE` each statement first, which takes exactly one. It then accepts only statements that
begin like a read, refuses executable comments and `INTO OUTFILE`, and runs each inside
`START TRANSACTION READ ONLY`. `SET`, `CALL` and transaction commands never get through, since
they could end that transaction. `USE` cannot be prepared and must be followed by one name.

The driver takes no stream, so a tunneled connection goes through `Tunnel::forward_once`, a
port of 127.0.0.1 that accepts one connection. TLS checks the certificate against the
database's host name. The driver is told not to move to the server's local socket.

`mysql_plan.rs` is the planner. MySQL cannot undo everything a statement does, so it runs
`EXPLAIN ANALYZE` only on reads, inside `START TRANSACTION READ ONLY`, and only estimates the
plan of a write. It explains on a connection of its own, which `cancel` kills.

`mysql_edit.rs` is the table editor. It reads with the filter on a connection of its own, in a
read-only transaction, after the server has prepared the whole query as one statement. The
statements of a change need each column's type, so the session keeps the columns of the tables
it loaded; apply reads them again inside its transaction and refuses if they differ. Each row
is selected `FOR UPDATE` before it is changed, since an update that changes nothing counts no
row.

## SQL Server

`drivers/sqlserver.rs` uses `mssql-tds`, Microsoft's Rust implementation of TDS (MIT), with the
system's TLS (OpenSSL on Linux). It was chosen over `tiberius`, which has had little upkeep,
and over community forks, since this code handles passwords. It keeps one editor connection
and one catalog connection, and does not let the driver reconnect on its own. Browsing other
databases uses three-part names, which Azure SQL Database does not allow. Through a tunnel it
connects to a single-use local port, as MySQL does, and checks the certificate against the
server's name.

The profile has no field of its own for SQL Server: the instance name is part of the host, as
`server\instance`, and the SSL modes mean Optional (`off`), Mandatory with Trust server
certificate (`prefer`), Mandatory (`require`) and Strict (`verify-full`).

`tsql.rs` reads scripts for the driver and `guard.rs`. It does not parse T-SQL: it lexes it,
splits at `GO`, and works on the tokens. Read-only is described in [SPEC.md](../SPEC.md#safety);
a change there needs a way out added to the tests in `tsql/tests.rs` and
`tests/sqlserver.rs`. The driver values arrive typed, and `drivers/sqlserver_value.rs` writes
them as text.

`sqlserver_edit.rs` is the table editor and `sqlserver_structure.rs` the structure view. The
editor reads each column as text the server writes, and compares it with that same text before
changing a row. The filter is checked by `tsql/filter.rs`; a change there needs a way out added
to its tests and to `tests/sqlserver_table_editor.rs`. Each statement is followed by
`SELECT @@ROWCOUNT, @@TRANCOUNT`, which must both be one.

The SQL Server tests pass without running when nothing listens on port 51433, and fail instead
when `CI` is set.

`sqlserver_import.rs` runs a file in one transaction with `XACT_ABORT` on. A rollback does not
tell whether a file committed from inside dynamic text, so a temporary table is created in the
transaction: if it is there afterwards, without the transaction, it was committed. The checks
on the file's batches are in `tsql/tools.rs`.

`sqlserver_plan.rs` compiles every statement under `SHOWPLAN_XML` first, which runs nothing, and
measures only a single query that `tsql::reads_only` accepts. The interface parses the XML.

`sqlserver_profile.rs` reads `sys.dm_exec_query_stats` on the catalog connection.

## Redis

`drivers/redis_store.rs` uses the `redis` crate (redis-rs) for the protocol only: the app opens
the stream itself, a socket or a channel of the SSH tunnel, adds TLS with rustls and hands it
over, so no local port is opened. It keeps one connection for the keys screen and one for each
other database the tree opens.

A key-value engine has no tables. `Session::keys` returns its `KeyStore`
(`drivers/keys.rs`), which the keys screen, the slow log and the transfer of keys use; the
table methods of `Session` answer that they are not available. `Session::execute` runs the
console: `redis_script.rs` reads one command per line, for the driver, `guard.rs` and
`redact.rs`. `drivers/redis_gate.rs` is the only way a command leaves the session: an
allow-list that says whether each reads, writes, removes or replaces, with writes only on a
writable session. A change there needs tests. An edit watches the key, compares it with what
was read and writes in `MULTI`. `key_transfer.rs` writes keys to JSON and back.

With Sentinel the driver asks for the master's address, and with a cluster it reads `CLUSTER
SLOTS` and routes each command itself (redis-rs's cluster client cannot be handed a stream, so
it could not go through the tunnel).

## Oracle

`drivers/oracle.rs` uses `oracledb`, Oracle's own thin driver (UPL or Apache 2.0), pinned
while it is a beta. It blocks, so every call runs on a thread of its own. It keeps one editor
connection and one catalog connection, read-only.

The driver has no call that stops a statement and takes no stream, so a connection goes through
`oracle_relay.rs`, a port of 127.0.0.1 that accepts one connection, forwards whole packets
and, to cancel or at the query timeout, adds Oracle Net's interrupt marker. It also leads into
the SSH tunnel. It cannot do either inside TLS, so a `tcps` connection is the driver's own and
only has the driver's time limit.

`oracle_import.rs` runs a file in one transaction and reads the transaction's id after each
statement to tell whether the file committed. `oracle_plan.rs` uses `EXPLAIN PLAN` and runs
only a query, on a read-only session, to measure it. `oracle_profile.rs` reads `V$SQLAREA` on
the catalog connection. `oracle_stop.rs` interrupts the work of the first two.

`oraclesql.rs` lexes scripts for the driver, `guard.rs` and `redact.rs`. Read-only is
described in [SPEC.md](../SPEC.md#safety); a change there needs a way out added to the tests in
`oraclesql/tests.rs` and `tests/oracle.rs`. The profile's `oracle` field holds what only Oracle
has (connect by, role, wallet folder), and `database` the service name, SID or TNS name.

## Cassandra

`drivers/cassandra.rs` uses `scylla`, the maintained driver of ScyllaDB, which also speaks to
Apache Cassandra, with rustls. `cql.rs` lexes a script, splits it and keeps the read-only
allow-list; the protocol takes one statement per request, so a split that differed from the
server's would fail rather than run more. `USE` goes through the driver, which applies it to
all its connections. As SQL Server does with the instance, the profile's host also holds the
local datacenter: `contact1,contact2/datacenter1`.

The driver takes no stream, so a tunneled session keeps one `Forward` for its life, every node
address is translated to it and only one node gets a connection pool. `cassandra_tls.rs` also
takes a certificate that names a contact point, since the driver asks for the node's address.

Cancel only stops waiting. `Session::table_keys` tells the editor the keys of a table; other
engines answer that there are none.

`drivers/cassandra/` holds the rest. `edit.rs` is the table editor: every write is a
lightweight transaction, and `cql::is_literal` is what lets a typed value into a statement.
`import.rs` writes rows one at a time, `schema.rs` is the structure and diagram, and
`trace.rs` the planner. `cassandra_value.rs` writes values as CQL literals, which CQL inserts
replay; a change there needs the value added to the round trip in `tests/cassandra.rs`.

## AI access (MCP)

`teiu-studio mcp` is a process of its own, started by the assistant: `main.rs` hands it to
`mcp::run_stdio` before Tauri starts, so no window opens. It speaks MCP on standard input and
output through `rmcp`, the official SDK. It reads `connections.json` and `mcp.json` on every
call, reads passwords from the system's password store and connects by itself. On macOS they are
all in one Keychain item (`store/vault.rs`), which both processes change under `vault.lock`. The app is the
only writer of `mcp.json` (`mcp_commands.rs`); changing where a connection leads, or deleting
it, removes what assistants were given on it.

A call goes through `mcp::service`: server on, token known, connection given, tool allowed,
checks of the request, approval when the tool is Ask or the statement may remove data and the
limit is not Allow (after which the permissions are read
again), then a session with the row and time limits, and the activity log. The session is
opened as read-only, except for `run_write`, `import` and `restore`, after their approval when
one is due. On production, which opens without write access, those need
`Grant::production_writes`; a connection marked read-only never writes.

| File in `src-tauri/src/mcp/` | |
|---|---|
| `config.rs` | tools, presets, limits, assistants and tokens |
| `service.rs` | the steps of a call |
| `server.rs` | the protocol, and the list of tools |
| `engines/` | `EngineTools`, what each tool does per engine |
| `sql.rs` | what an SQL or CQL read may be, with and without hidden columns |
| `sql/write.rs` | which writes are known to remove nothing, and writes with hidden columns |
| `files.rs` | the folder of an assistant's files, and private copies to restore from |
| `library.rs` | history and saved queries of one connection |
| `backups.rs` | listing, making and restoring backups |
| `text.rs` | taking connection details out of text |
| `hidden.rs` | hidden names, and their removal from values |
| `bridge.rs` | asking the running app, over a socket or named pipe |
| `activity.rs` | the log |

**What a read may be.** The session is opened with `read_only`, so each driver's own guard
applies. `sql.rs` then accepts only what its small lexer can read for certain: one `SELECT`, no
comments, functions from a list. With hidden columns the query must also fit a grammar in which
every column is found in the catalog. Widening either needs tests that try to get through it.

**The bridge.** The app writes a random secret and the socket's address to `mcp_bridge.json`,
readable by the user alone. Both sides sign their message with it, the answer included, over
the request's nonce. Any failure is a refusal.

### Adding a tool

1. Add its method to `EngineTools` and write it for SQL and Cassandra, MongoDB and Redis; an
   engine it does not apply to is excluded in `Tool::applies_to`.
2. Parse its arguments in `Service::prepare`, check what can be checked before anyone is asked,
   and give the statement exactly as it will run: that is what the user approves. A file is
   read, or copied, here, and only what was taken is used afterwards.
3. Add it to `config::Tool` and to `server::tools` with its schema.
4. Apply the hidden columns to everything it returns, or name it in
   `Tool::refuses_hidden_columns`, and apply the limits of the grant. A tool that writes data is
   named in `Tool::changes_data`: it is off on production until confirmed, unavailable on
   read-only connections, and says what is destructive for `Limits::destructive`.
5. Add tests in `tests/mcp.rs` that try to get past each rule, on every engine.

## Adding an engine

1. Implement `Session` in `src-tauri/src/drivers/`, and open it in `drivers::connect`, the only
   place that chooses a driver. The engine is part of the profile and cannot change once saved.
2. Give `guard.rs` the engine's dialect, with tests for the syntax it could misread.
3. Set `supported` for the engine in `src/app/engines.ts`, which holds its port, default database
   and SSL modes, and add its editor dialect in `features/code/grammar.ts`.
4. Say which screens work with it (`allTools` and `worksWith` in `engines.ts`) and disable the
   others: the formatter, the planner, the profiler and backup are written for PostgreSQL.
5. Add tests against a real server in `dev/docker-compose.yml`.
6. Give MCP its `EngineTools` and, for an SQL engine, its rules in `mcp/sql.rs`.
