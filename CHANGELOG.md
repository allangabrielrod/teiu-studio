# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- AI access, first part: `teiu-studio mcp` lets an assistant describe the schema and read from
  the connections it was given, on every engine, with hidden columns, row and time limits and
  an activity log. It is off by default.
- The **AI access (MCP)** screen: the server's switch, assistants and their configuration,
  presets, tools, limits and hidden columns per database, revoking, and the activity log.
- AI access: a dialog asks you to **Deny** or **Allow once** what an assistant wants to do when
  its permission is Ask. It shows the whole request, and denies it after 60 seconds.
- AI access, the other tools: sample rows, ER diagram, query plans and profile, history and
  saved queries, writes, export, import, and backup and restore, on the engines where the app
  has them. Writes, imports and restores are asked about every time and never happen on
  production or read-only connections.
- Oracle tables: the structure with **Add column**, the table editor, which reviews the SQL
  before applying it in one transaction, the ER diagram, SQL inserts in export and **Format**.
- MongoDB: sort and projection, history and saved queries, a structure view with the fields of
  a sample and the indexes (create and drop), a query planner over `explain`, a profiler with
  its level, export to JSON and CSV, import of both, and backup and restore with `mongodump`
  and `mongorestore`. Read-only and production connections cannot import, restore, change
  indexes or change the profiler's level.
- SQL Server backup and restore, manual and scheduled, with SQL Server's own `BACKUP` and
  `RESTORE`. The files stay on the server's disk. Restores are verified first, and replacing a
  database leaves it untouched if the restore fails.
- MongoDB connections, by fields or a connection string, with TLS and SSH tunnel, an object
  browser, and a documents screen with a JSON filter, tree, JSON and table views, and adding,
  editing and deleting one document. Read-only and production connections cannot write.
- SQL Server: import of CSV, JSON and SQL files, in one transaction, with batches that may not
  be undone confirmed first; a query planner that measures queries and only estimates the plan
  of statements that write; and a profiler over the statistics of cached queries.
- Redis connections to standalone servers, with TLS and SSH tunnel, a tree of databases, key
  prefixes and ACL users, and a keys screen that searches with `SCAN` and shows, edits,
  expires and deletes strings, hashes, lists, sets and sorted sets. Read-only and production
  connections cannot write, and deleting is confirmed.
- Redis: a command console with history and saved commands, the slow log as the profiler,
  export and import of keys as JSON, and Sentinel and Cluster connections. The console only
  sends commands of an allow-list, never writes on a read-only connection, confirms those that
  remove or replace data and keeps passwords out of the history.
- Oracle connections by service name, SID or TNS name, with role, TLS and SSH tunnel, without
  Oracle client libraries; an object browser with packages, materialized views, synonyms and
  types, and a PL/SQL editor with completion, `/`-terminated blocks, errors with their line,
  cancel and query timeout; history, saved queries and CSV and JSON export. Changes wait for
  `COMMIT`. Read-only and production connections only run queries, and destructive statements
  are confirmed.
- Oracle import of CSV, JSON and SQL files, with statements that may not be undone confirmed
  first; a query planner that measures queries and only estimates the plan of statements that
  write; and a profiler over the statements in the shared pool. Backup and restore are not
  offered for Oracle: Data Pump and RMAN run on the server, and the app says so.
- Cassandra: a table editor whose changes never overwrite newer data, table structure with Add
  column, a diagram of the tables of a keyspace, CSV, JSON and CQL import, CQL inserts of a
  table, Format query and, as the query planner, the trace of a `SELECT`. Cassandra has no
  transaction: a failure says what stays applied. There is no profiler or backup.
- Cassandra connections with contact points, local datacenter, keyspace, TLS and SSH tunnel,
  a tree of keyspaces, tables, materialized views, user types, functions and roles, and a CQL
  editor with completion that shows the partition and clustering keys of the table queried.
  Read-only and production connections only run `SELECT`, `USE`, `LIST` and `DESCRIBE`, and
  `DROP`, `TRUNCATE` and every `DELETE` are confirmed.
- SQL Server connections with SQL Server authentication, encryption options, named instances
  and SSH tunnel, an object browser, and a T-SQL editor with completion, `GO` batches, several
  result sets, cancel and query timeout; history, saved queries and CSV and JSON export.
  Read-only and production connections only run queries, and destructive statements are
  confirmed. Backup does not work with SQL Server yet.
- SQL Server tables: the structure with **Add column**, and the table editor, which reviews the
  SQL before applying it in one transaction.
- SQL Server: ER diagram with **Export PNG**, export of query results and tables as SQL
  inserts, and **Format**, which leaves a script unchanged when its meaning could change.
- Import of CSV, JSON and SQL files into MySQL. A SQL script with statements that cannot be
  undone, such as `CREATE` or `ALTER`, asks for confirmation, and a failed import says what
  stayed in the database.
- MySQL connections, with SSL and SSH tunnel, an object browser with stored procedures,
  functions, views and events, and an editor with completion, cancel, query timeout and
  `DELIMITER`. Read-only and production connections only run statements that read.
- **Format** for MySQL queries. It keeps the case of words that may be table names, and leaves
  a script unchanged when its meaning could change.
- ER diagram of a MySQL database, with its tables, keys and **Export PNG**.
- MySQL tables: the structure with **Add column**, and the table editor, which reviews the SQL
  before applying it in one transaction. Tables whose engine cannot undo changes, such as
  MyISAM, are not written.
- Query results and tables of MySQL connections can be exported as SQL inserts.
- Query planner for MySQL. Statements that only read are measured; writes show the estimated
  plan and are not run.
- Profiler for MySQL, from `performance_schema` statement digests.
- Backup and restore of MySQL databases, scheduled ones included, with `mysqldump` and `mysql`.
- Saved queries and their folders can be renamed and deleted. Deleting a folder keeps its
  queries, in no folder.
- SSH tunnels can sign in with the keys in `ssh-agent` or with a password, kept in the system
  password store.
- Backup and restore, scheduled ones included, work through an SSH tunnel. `pg_dump` and
  `pg_restore` connect to a port of 127.0.0.1 that is open only while they run.
- **Choose a key file** opens a file dialog for the SSH private key.
- SSH host certificates signed by an authority on a `@cert-authority` line of `known_hosts`
  are accepted.

### Changed

- The app now needs macOS 10.15 or later (it was 10.13), which the SQL Server driver requires.
- The app reads much less at startup: screens, the SQL editor and the mascot drawings load when
  first used.
- Spacing is the same on every screen: the content of each panel starts where its title and
  table columns do.

### Fixed

- At the smallest window size, buttons of the table editor, ER diagram and Redis key bars are no
  longer cut off, messages in the results no longer lose their top and bottom, the AI access
  permissions can be scrolled, and long dialogs fit the window.
- The query planner shows the elapsed time while `EXPLAIN ANALYZE` runs.
- The Profile tab no longer shows the results when the tab has no successful run to profile.
- The description of the latency chart, read by screen readers, says which minutes were slow.
- The mascot keeps animating when the system pauses animated images.
- The query history also records what the query planner, the table editor's Apply and Add
  column run, including failed runs.
- **Into table** of an import no longer lists views and materialized views.
- **Open backups** is also offered after a destructive statement that returns rows.
- Editor suggestions say whether a name is a table, view, schema or keyword, as columns already
  showed their data type. A name with a dot in it is suggested whole.
- Labels, error hints and error messages that stayed in English are translated, including
  those about import files, the PostgreSQL client tools and SSH tunnels. A duplicated
  connection is named in the current language.

## [0.1.0] - 2026-12-23

First release, for PostgreSQL.

### Added

- Scheduled backups for each connection, daily or weekly at 02:00 while the app is open, off
  until turned on, with removal of old scheduled backups (the last 7, 30 or all are kept). The
  backup defaults in Settings now work.
- Home screen for those who have connections, also reached from the top bar: command search,
  recent connections, recent saved queries, and slow queries and backups that need attention.
- Profiler: queries per minute, mean latency, slow queries, connections, a latency chart,
  session recording and the slowest queries, from `pg_stat_statements`.
- Profile tab next to the results, with the timing of the last run.
- The dock or taskbar icon takes the colors of the selected theme while the app is running, and
  the Windows and Linux icons now fill the tile.
- Backup and restore, using the installed `pg_dump` and `pg_restore`: back up a database, with
  optional compression and password encryption, and restore into a new database or over an
  existing one. A confirmed destructive statement offers to open the backups.
- Query timeout (30 seconds by default) for Run and Explain, and disconnection of idle
  connections (after 30 minutes by default) that never drops an open transaction or unsaved
  edits. Both are set in Settings.
- Editor settings, with a live preview: code font size, tab width, autocomplete, uppercase
  keywords, line wrapping, and how many rows of each result are kept (up to 1,000).
- Command search with `⌘/Ctrl K` or the field in the top bar: connections, tables, saved
  queries and commands.
- The object browser remembers what was open, and each connection the last database picked,
  falling back to its default one if that cannot be opened.
- Saved queries: save a tab with the Save button or `⌘/Ctrl S`, and find it in a screen with
  folders, search, favorites and a preview. A query that may contain a password is not saved.
- Desktop app for PostgreSQL built with Tauri 2, Rust and React.
- Saved connections, with passwords in the system password store.
- Object browser and database selector.
- SQL editor with completion, run and cancel.
- Result grid showing up to 1,000 rows per result.
- Confirmation of destructive statements and read-only production sessions.
- Format query button and `⌘/Ctrl Shift F`, for the selection or the whole editor.
- Query history: a screen with search and connection filter, and a History tab next to the
  results. Kept on this computer (last 1,000 runs), with passwords removed.
- Fifteen themes; English (US), Portuguese (Brazil), Spanish and Simplified Chinese.
- CI, contributor and architecture docs, and the MIT license.
- Settings screen with theme previews, language, shortcuts and about, opened from the rail or
  with `⌘/Ctrl ,`.
- Query planner: `EXPLAIN ANALYZE` of one statement as a step tree with times and, in simple
  cases, an index suggestion. It asks and blocks as Run does.
- Column suggestions show the data type, and Tab inserts the highlighted one.
- A failed connection says what to check, under the server's error.
- `⌘/Ctrl T` opens a new query tab.
- The editor keeps each tab's selection and undo history when you switch screens.
- Table editor: open a table from the tree, filter it, and add, edit or delete rows, reviewing
  the SQL before it runs in one transaction.
- Table structure: columns with their keys, indexes, and **Add column**, which shows the SQL before
  it runs.
- ER diagram of a schema, from the rail or a table's Diagram view: tables with their keys and
  foreign key lines, dragging, zoom, **Auto arrange** and **Export PNG**.
- Export of query results and tables as CSV, JSON or SQL inserts.
- Import of CSV and JSON files into a table, and of SQL files, in one transaction, by file
  dialog or drag and drop.
- SSH tunnel for connections, signing in with a private key, with host key verification.
- Read-only connections run each script in a transaction it cannot leave, and `EXPLAIN ANALYZE`
  keeps nothing the statement changed.

### Known limitations

- Only PostgreSQL. Read-only mode is not a permission system: for a real guarantee, connect with
  a database user that cannot write.
- Backup and restore need `pg_dump` and `pg_restore` installed, and do not work through an SSH
  tunnel.
- The installers are not signed with a developer certificate, so macOS and Windows warn when the
  app is first opened.
- Not tested by hand on Windows or Linux, and TLS connections were not tested against a server.
