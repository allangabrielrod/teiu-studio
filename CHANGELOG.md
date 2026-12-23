# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Security

- A script could write on a read-only connection, for example with `BEGIN READ WRITE`. Each
  read-only run now happens in a transaction it cannot leave.
- `EXPLAIN ANALYZE` no longer keeps what the statement changed.
- The table editor no longer overwrites or deletes a row that someone else changed.
- `MERGE` statements that delete, and column type changes with `USING`, ask for confirmation.
- A stored password is not sent over weaker encryption than it was saved with.
- Secrets such as tokens and API keys are also removed from the history.

### Fixed

- The app's name is written Teiú Studio everywhere. New backups go to
  `Documents/Teiú Studio/backups` unless another folder was chosen.
- Dates and times are written the same way on every screen, and the row estimate of a
  confirmation follows the language.
- The status bar shows whether the connection can write.
- Checkboxes take the theme's color, the backup folder is readable in a small window, and the
  profiler's empty chart says it is measuring.

### Removed

- The theme and language pickers in the status bar. Both are in Settings.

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
