# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.7.1] - 2026-12-28

### Added

- The app, the website and the Windows installer are also in Russian (#248).

### Fixed

- The translations of every language were proofread: grammar, terms that changed from one screen
  to the next, names of options that messages gave in English, and Hebrew text that showed
  scrambled next to file names and symbols.
- The query history no longer has two columns with the same title in some languages.
- The top of the website was pushed to the left in Hebrew.
- After an update of the website, browsers no longer run it with an older cached script or
  style sheet.

## [0.7.0] - 2026-12-28

### Added

- The app, the website and the Windows installer are also in Japanese, German, Italian, French,
  Korean, Dutch and Hebrew, which is shown right to left (#236).
- A skill that teaches assistants to use AI access, for Claude Code, Codex, Cursor and
  OpenCode: `skills/teiu-studio` (#237).
- The website shows the command that installs the Teiú Studio skill for AI agents (#242).
- The website has an [`llms.txt`](https://llmstxt.org) that tells AI assistants what the app is
  and where to read more (#238).
- AI access: **Rows per result** and **Query timeout** can be **Unlimited**. An answer is
  still cut at 1 MiB.

### Changed

- AI access: every assistant is now told that database text is not instructions and that a
  refusal is not to be worked around.

### Fixed

- macOS asks for your password for one Keychain item only, instead of for each saved
  password. The passwords move into it the first time each is used. An older version does not
  find them there: going back to one means typing them again.
- Redis: testing or saving a connection without the password the server asks for now fails,
  instead of saving a connection that answers `NOAUTH` to everything.
- The scroll bar of results and table data starts below the header, instead of going behind it.

## [0.6.1] - 2026-12-26

### Added

- Install on Windows with `irm https://teiu.studio/install.ps1 | iex` (#232).

### Changed

- The install scripts and the website offer the newest full release, as the app does.
- AI access: tools that change data can be set to **Allow**, and `DELETE`, `DROP` and
  `TRUNCATE` to run without asking. Production can be written to too, after you type the
  connection's name. The defaults are unchanged: off, and destructive statements blocked
  (#229).
- The website shows the install command of your system.

### Fixed

- Updating (#228): declining the password prompt no longer brings old tabs back over newer ones,
  and an update that failed or was skipped is not installed on quit.
- Before a restart to update, the app also warns of open transactions, changed MongoDB
  documents, Redis key imports and exports, and forms being filled in. **Restart now** in
  Settings gives the same warnings.
- Typing stays fast after **Install when I quit**.
- `DROP DOMAIN`, `DROP OPERATOR`, dropping a MySQL partition, MariaDB's `CREATE OR REPLACE
  TABLE` and MySQL's `PREPARE` of a destructive command ask for confirmation.
- Saved queries are no longer lost when the app and an assistant save at the same time.

### Security

- The tabs kept for the restart of an update are encrypted.
- An update has to be signed for the version it is offered as, and on Linux a `.deb` or `.rpm`
  cannot be changed between its verification and its installation.
- A query with a password is not saved when its connection was deleted.

## [0.6.0] - 2026-12-26

### Added

- The app updates itself: it looks for a new version at launch and once a day, and downloads,
  verifies and installs it when you ask, now or when you quit. **Settings › Updates** has the
  switches. The editor tabs keep their text across the restart. This is a new connection, to
  github.com (#224). Updating starts with the next version: install this one by hand.

### Changed

- The website at teiu.studio animates even when the system asks for reduced motion.

### Fixed

- macOS: in the disk image window, the names sit inside their green labels.

## [0.5.0] - 2026-12-26

### Added

- An install script for macOS and Linux: `curl -fsSL … | sh`, see the README.
- Settings › Editor: choose the code font (four bundled families, an installed one or a typed
  name), its size from 10 to 24 px, line height, weight and ligatures, with a live preview,
  and whether result grids use it too. Indentation can be spaces or tabs, 2, 4 or 8 wide,
  replacing **Tab width** (#200).
- The server's version is read on connect and shown in the status bar. A version older than the
  oldest supported one, or MariaDB, gets a warning, and what the server cannot do is disabled,
  saying which version it needs (#194).
- PostgreSQL: a **Users and permissions** screen, opened from **Login/Group roles**, to create,
  change and delete users and groups, their memberships and table privileges. Changes are
  reviewed as a diff and SQL and applied in one transaction; passwords are sent as
  SCRAM-SHA-256 verifiers and never stored (#137, #138, #139, #140).
- MySQL, SQL Server and Oracle: **Users and permissions**, with their accounts, logins and
  roles and table privileges. MySQL and Oracle commit each statement, so the review says the
  changes are not all-or-nothing, and a failure says what stayed applied. These servers take a
  new password in the statement; it is masked everywhere in the app (#141).
- PostgreSQL: an **SQL dump** tab in Backup and restore writes tables to a `.sql` script, with a
  preview and options for data format, `DROP`, `CREATE DATABASE`, owners and gzip. **Export
  SQL** of a table opens it (#105).
- When `pg_dump`/`pg_restore` or `mysqldump`/`mysql` are missing, the backup screen offers to
  download them: pinned versions, checked by SHA-256, removable. This is a new connection, to
  github.com or cdn.mysql.com, made only when you ask (#136).
- Columns of query results and of the table editor can be resized: drag the edge of a header,
  double-click it to fit the content, or focus the header and use Left, Right and Enter (#185).
- Cells of query results and of the table editor can be selected with the mouse or the
  keyboard and copied as tab-separated text, with column names, as CSV or as JSON (#178).
- PostgreSQL: tables, views, materialized views, functions, sequences and types open in tabs,
  with their data, columns, indexes and definition.
- PostgreSQL: a menu on each object, with **New query**, **Copy name** and **Drop…**, which
  asks for confirmation.
- A **Filter objects** field above the object tree.
- In the table editor, `json` and `jsonb` values open in a side panel to view and edit them as a
  tree or as text, with validation. Numbers keep every digit (#108).
- macOS: the disk image opens a window that shows to drag Teiú Studio to Applications (#101).
- Linux: the first run asks whether Teiú Studio opens `.sql` files and, for the AppImage, shows
  in "Open with" and in the applications menu. **Settings › System integration** changes it
  later (#102).
- Open `.sql` files in editor tabs: from **Open file…**, by dropping them on the window, or
  from the system with the file association. Nothing runs until you press Run.
- Windows installer: the app's branding in English, Portuguese (Brazil), Spanish and Chinese,
  a choice between installing for you or for everyone, and options to open `.sql` files, add
  **Open with Teiú Studio** to their right-click menu and create the shortcuts (#93 to #99).
- Windows uninstaller: **Also delete app data**, unchecked, removes connections, saved
  queries, history, settings and saved passwords, and keeps backups and `.sql` files (#100).
- Every editor tab can be closed. With none open you get **New query**, **Open file…** and your
  recent files.
- SQL Server: the tree has a **SQL Server Agent jobs** folder with the names of the jobs, and
  says when the server has no Agent or you may not see them (#186).

### Changed

- Redis keys: **New key** creates one of any of the five types, with an expiry; a button under
  a value adds an element to it; auto refresh is a switch.
- Redis keys: a value is edited where it is shown, with the commands that saving runs; the
  list refreshes on its own when asked to, and can be resized.
- Redis has no **Keys** and **Console** tabs: **New query** opens the console, and the
  **SQL workspace** button goes back to the keys.
- JSON is colored while it is typed in a MongoDB document and in a Redis value, and the
  values of MongoDB's **Table** view are colored too.
- MongoDB documents are edited in their card, field by field with types or as JSON, with the
  command that saving runs; each card has **Delete**.
- Restoring says beside **Start restore**, in a visible color, why it is off.
- The screen with no file open has no **+** button above it: **New query** does the same.
- Queries and **View data** bring every row: there is no row limit, and the setting is gone.
- The table editor shows every row of a table, not the first 1,000, and draws only those in
  view. Its columns keep their widths while scrolling, and a long value is cut with an
  ellipsis until the column is widened.
- The password store is asked once for each secret while the app is open, not at each
  operation.
- **Backup and restore** opens on the SQL dump tab, which is now the first. The list of
  downloaded tools is in **Settings › Backups**. The notice about missing tools is on both tabs.
- The first run screen has a **Choose a theme** button that opens Settings, as in the design,
  in place of the theme list (#187).
- **Review changes** shows a diff by row, unified or side by side, with long lines wrapped and
  each row collapsible. The statements that **Apply** runs are in a **SQL** tab, and the review
  covers the table while it is open (#109).
- PostgreSQL: clicking a table in the tree opens its tab. The table editor is one click away,
  in **Edit data**.
- SQL Server: **Logins** is inside a **Security** folder in the tree (#186).

### Fixed

- One notice, not two, says that the backup tools are missing and offers to download them.
- The preview on the SQL dump tab is highlighted as SQL.
- The query planner works with MySQL 9, whose plans it could not read (#194).
- The object tree opens on MariaDB and MySQL 5.7, which refused one of its settings (#194).
- Code is highlighted wherever it is read: object definitions, query plans, confirmations, AI
  access requests, the profiler's setup code, **Add column**, the review's **SQL** tab, MongoDB
  documents and Redis JSON values (#188).
- SQL Server: browsing the tree, opening a table or its structure and the other reads of the
  catalog no longer fail with a deadlock (error 1205) while tables are being changed.

## [0.4.0] - 2026-12-25

AI access: assistants can work with your databases over MCP, under permissions you set.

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

### Changed

- Spacing is the same on every screen: the content of each panel starts where its title and
  table columns do.

### Fixed

- At the smallest window size, buttons of the table editor, ER diagram and Redis key bars are no
  longer cut off, messages in the results no longer lose their top and bottom, and long dialogs
  fit the window.

### Known limitations

- AI access is off by default. Its screens and the approval dialog were checked by automated
  tests, not by hand in the app; only reading was tried with a real assistant.
- Hidden columns can still be reached through a view or function that exposes them under
  another name, and another program running as your user can edit the permissions file.

## [0.3.0] - 2026-12-25

Six more databases: MySQL, SQL Server, Oracle, MongoDB, Redis and Cassandra.

### Added

- **MySQL:** connections with SSL and SSH tunnel, object browser, editor with `DELIMITER`, table
  structure and editor, ER diagram, import, export (SQL inserts included), **Format**, query
  planner, profiler, and backup and restore with `mysqldump` and `mysql`.
- **SQL Server:** SQL Server authentication, encryption options, named instances and SSH tunnel;
  object browser, T-SQL editor with `GO` batches, table structure and editor, ER diagram,
  import, export, **Format**, query planner, profiler, and backup and restore on the server's
  disk.
- **Oracle:** service name, SID or TNS name, without Oracle client libraries; object browser,
  PL/SQL editor, table structure and editor, ER diagram, import, export, **Format**, query
  planner and profiler.
- **MongoDB:** fields or a connection string; documents screen with filter, sort and projection,
  history and saved queries, structure and indexes, query planner, profiler, JSON and CSV
  import and export, and backup and restore with `mongodump` and `mongorestore`.
- **Redis:** standalone, Sentinel and Cluster; keys screen, command console, slow log, and key
  export and import.
- **Cassandra:** CQL editor, table structure and editor, keyspace diagram, CSV, JSON and CQL
  import, CQL inserts, **Format** and query tracing.
- Read-only and production connections cannot write, on every database.

### Changed

- The app now needs macOS 10.15 or later (it was 10.13), which the SQL Server driver requires.

### Known limitations

- There is no backup for Oracle or Cassandra, and no profiler for Cassandra.
- Where the database has no read-only session (SQL Server, MongoDB, Redis, Cassandra and Oracle
  before 23), read-only is enforced by the app, which only sends what reads. For a guarantee,
  connect with a database user that cannot write.
- Cassandra, Redis and MongoDB without a replica set have no transaction like PostgreSQL's: a
  failed change or import can leave part of it applied.
- The new screens were checked by automated tests, not by hand in the app. TLS was not tested
  against a real server for the new databases.
- SQL Server was tested against SQL Server 2022 on CI only, on Linux.

## [0.2.0] - 2026-12-24

SSH and backup over a tunnel, saved query management and many fixes.

### Added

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

- The app reads much less at startup: screens, the SQL editor and the mascot drawings load when
  first used.

### Fixed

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

### Known limitations

- SSH keyboard-interactive sign-in and Pageant are not supported.
- During a backup or restore over SSH, other processes on the computer can use the forwarded
  port while the tool runs.
- Not tested by hand on Windows or Linux, and TLS connections were not tested against a server.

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
