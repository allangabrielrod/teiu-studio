# Teiú Studio specification

What Teiú Studio is meant to be, screen by screen, and how much of it exists.

The source of truth for layout and wording is the design on claude.ai:

| Artifact | Version read | Contents |
|---|---|---|
| [teiu studio](https://claude.ai/artifact/8VbNmg24HzCqgMg8W3vGko) | `1797990141-7131` | 30 screens at 1280 × 832 |
| [teiu studio Design System](https://claude.ai/artifact/6ZawBZ9KPJ5CHqkDXnEHBA) | `1797990094-6c22` | Tokens, mascot, icons, translations, guidelines |

The screens are prototypes with sample data: they define appearance and interaction, not
behavior against a real server. Where this file has to choose, it says so.

Status marks used below:

- **Done**: implemented.
- **Partial**: implemented with the gaps listed.
- **Planned**: designed, not implemented.

Contents: [Product](#product) · [Platforms and window](#platforms-and-window) ·
[Layout](#layout) · [Appearance](#appearance) · [Languages](#languages) ·
[Connections](#connections) · [Server versions](#server-versions) · [Object browser](#object-browser) · [SQL workspace](#sql-workspace) ·
[Safety](#safety) · [Other screens](#other-screens) · [NoSQL screens](#nosql-screens) ·
[Settings](#settings) · [AI access](#ai-access-mcp) · [Shortcuts](#shortcuts) ·
[Storage and security](#storage-and-security) · [Delivery phases](#delivery-phases) ·
[Open questions](#open-questions)

## Product

A desktop tool to connect, query and manage SQL and NoSQL databases.

- **Name:** Teiú Studio. The *teiú* is the tegu lizard. Technical identifiers, such as the
  `teiu-studio` program, stay without the accent.
- **Tagline:** connect · query · manage.
- **Voice:** short and plain. Buttons name the action: "Run", "Save and connect".
- **Databases:** PostgreSQL, MySQL, SQL Server, Oracle, MongoDB, Redis and Cassandra.
  PostgreSQL exists today, and [MySQL](#mysql), [SQL Server](#sql-server), [Oracle](#oracle),
  [MongoDB](#mongodb), [Redis](#keys-redis) and [Cassandra](#cassandra) in part.
- **Account:** none. Everything stays on the user's computer.

## Platforms and window

**Partial**: built and tried on macOS only.

- Windows, Linux and macOS, built with Tauri 2 and Rust.
- The title bar looks like macOS on all three, with the window buttons on the left. macOS
  uses `titleBarStyle: Overlay` with the native buttons; Windows and Linux use
  `decorations: false` with drawn buttons and a drag region.
- Window: 1280 × 832, minimum 960 × 620.
- Shortcuts show `⌘` on macOS and `Ctrl` elsewhere.
- Text in the window chrome is not selectable, and the webview context menu is replaced.

## Installers and first setup

### macOS disk image

**Partial**: the layout was built and read back from the image, not looked at in Finder. Screen
`DiskImage`.

- The window is 660 × 420, with the app on the left, the Applications folder on the right, and a
  background with the heading and the arrow in 1x and Retina (`src-tauri/dmg`, made by
  `render.sh` from `background.html`).
- The heading is in English for every system language: a disk image has one background.
- Finder draws the window frame, both icons and their names, so the folder is the system's and
  the names are in Finder's font.
- Finder writes the names in black, or white in dark mode, over any background picture. Each
  has a mid-tone plate behind it, not in the design, to stay legible on the dark background.
- The release workflow keeps the layout step, which the bundler skips on CI, and fails when the
  image has no layout.

### Linux system integration

**Partial**: not tried on Linux. Screen `Integration`.

- Shown on the first run of the AppImage, `.deb` and `.rpm`, and never again after **Apply** or
  **Not now**. **Not now** changes nothing. It is not shown on macOS, Windows or unpacked builds.
- **Open .sql files with Teiú Studio** makes it the default app for `application/sql`, keeping
  the other applications in the list behind it. It turns **Show in "Open with"** on.
- **Show in "Open with"** and **Add to the applications menu** are choices for the AppImage.
  The `.deb` and `.rpm` declare both themselves, so there they show ticked and disabled, with
  "The installed package already does this" under **Open with**.
- Only the user's XDG folders are written, without elevated privileges: `mimeapps.list`, and
  for the AppImage a desktop entry (`teiu-studio-appimage.desktop`) and its icon.
  `update-desktop-database` refreshes the user's folder when the system has it.
- **Settings › System integration**, not in the design, shows what the system has and takes each
  choice back. An AppImage that was moved leaves the menu until a choice is changed there.
- Colors come from the theme, and the icon follows it.

## Layout

The working screens share one frame:

| Area | Size | Contents |
|---|---|---|
| Title bar | 32 px | Mascot and screen title. |
| Top bar | 46 px | Home link, engine and database, environment chip, command search. |
| Rail | 60 px | One icon per tool. |
| Side panel | 224 px, or 272 px with the object tree | Tree, folders or settings sections. |
| Main | rest | Panels with a 10 px gap, 1 px borders, 10 px radius. Content starts 12 px from a panel's edge. |
| Status bar | 26 px | Connection state and access mode, encoding, version. |

Spacing inside panels and dialogs uses the design's space tokens (4, 8, 12, 16, 24 and 32 px).
On a short window the results panel keeps 224 px and the editor gives way.

The rail leads to: SQL workspace, saved queries, history, query planner, profiler, ER
diagram, import and export, backup and restore, AI access, and settings.

Two kinds of tabs:

- **Document tabs** are for open files only: joined to the editor, 2 px accent line on top,
  file icon and close button. Every one can be closed, the last too.
- **View tabs** (Results, History, Profile; Data, Structure, Diagram) are text with a 2 px
  accent underline on the active one.

## Appearance

**Done.**

### Themes

Screens use only role tokens (`bg`, `surface`, `surface-2`, `border`, `border-strong`, `text`,
`muted`, `accent`, `on-accent`, `selected`, `on-selected`, `string`, `danger`), so a theme is a
set of values. There are fifteen, named after the Caatinga, home of the teiu:

| Standard | High contrast (7:1 or better) |
|---|---|
| Teiu (`teiu`, default) | Caracara (`contrast`) |
| Jujube tree (`teiu-light`, brand light) | White wing (`contrast-light`) |
| Wild honey (`amber`) | Morning glory (`contrast-cream`) |
| Waterhole (`cyan`) | Golden trumpet (`contrast-yellow`) |
| Night cactus (`phosphor`) | Blue macaw (`contrast-sky`) |
| Thorn scrub (`lime`) | Umbu tree (`contrast-green`) |
| Coral tree (`coral`) | Turk's cap (`contrast-pink`) |
| Chapbook (`paper`) | |

### Type and shape

- Arimo for the interface and the wordmark, Fira Code for queries, data and keys. Both are
  bundled with the app, never loaded from the network.
- Flat fills and 1 px borders, no gradients or shadows.
- Pixel art is reserved for the mascot.

### Mascot

- One SVG coloring per theme. It is never rotated or redrawn.
- The animated version (blink, glance, tongue flick) is used wherever the mascot appears,
  including with reduced motion.
- Waits longer than half a second show the walking lizard with the elapsed time and a Cancel
  button. Buttons keep a plain spinner.

### Connection badges

A 22 × 16 badge with the engine's initials in `#101318`, the same in every theme. Vendors'
logos are not used.

| PostgreSQL | MySQL | SQL Server | Oracle | MongoDB | Redis | Cassandra |
|---|---|---|---|---|---|---|
| PG `#A3DF72` | MY `#5CC8C0` | MS `#B7A4E8` | OR `#E8C15C` | MG `#E59A6F` | RD `#7FB2E5` | CS `#E58FB4` |

### App icon

The tegu's head on a dark rounded square. **Done:** it follows the selected theme while the app
is running, with no setting for it; the installer, pinned shortcuts and Finder keep the default.
macOS keeps the platform margin and Windows and Linux fill the tile. On Linux under Wayland the
desktop may keep showing the default.

## Languages

**Done.** English (en-US, source and default), Português (Brasil), Español, 简体中文, 日本語, Deutsch, Italiano, Français, 한국어, Nederlands, עברית and Русский.
Hebrew is shown right to left; SQL, code and results stay left to right.

- Catalogs are keyed by the English text, with `{0}` for inserted values.
- Interface text is translated; SQL, object names and result data never are.
- The app's own error messages are translated too. What PostgreSQL, the client tools, the
  system and libraries say is shown as it came, as are the PostgreSQL names of plan steps.
- A duplicated connection is named in the current language, and keeps that name.
- Layouts allow about 30% more width for Portuguese and Spanish.

## Connections

### First run and home

| Screen | Status | Contents |
|---|---|---|
| `Welcome` | Done | Mascot, wordmark, tagline, "Add your first database to get started", **New connection** and **Choose a theme**. |
| `WelcomeBack` | Done | Command search, recent connections with time of last use, "Pick up where you left off" (saved queries, with links to them and to History), and "Needs attention": slow queries, outdated or verified backups. |

`WelcomeBack` is what the app opens on once there are connections, and the mascot and name in
the top bar lead back to it. Showing it reads only what is on this computer: it never connects
or reads a password.

- Up to four connections, the last used first. Use means connecting, opening or running a query.
- Up to four saved queries, the last run first. The section is hidden when there are none.
- **Slow queries** come from what the profiler last read since the app started, so there are
  none until it is opened.
- **Outdated backup:** a database whose newest backup made here is older than 3 days. One never
  backed up here is not listed. Scheduled backups are not announced here.
- "Needs attention" is hidden when there is nothing to report.

### New and edit connection

**Partial**: PostgreSQL, MySQL, SQL Server, Oracle, [MongoDB](#mongodb), Redis and
Cassandra.

The SSH tunnel signs in with a private key (typed or picked with **Choose a key file**), with
the keys in `ssh-agent`, or with a password; the design has none of these choices. The key's
passphrase and the SSH password go to the system password store. On macOS and Linux the agent
is the one in `SSH_AUTH_SOCK`; on Windows it is the OpenSSH agent service (not Pageant). The
password is sent with SSH's `password` method, so a server that only offers
keyboard-interactive is not supported.

The server's host key must be in the app's own `known_hosts` or in `~/.ssh/known_hosts`. An
unknown key is recorded only after the user confirms its fingerprint, and a changed or revoked
key is always refused. A host with no recorded key is also accepted, without that question,
when it presents a certificate signed by an authority listed for it on a `@cert-authority`
line of those files. The certificate must be within its validity, name the SSH host exactly
among its principals and carry no critical option, or the connection is refused. A recorded
key is never replaced by a certificate. Errors say whether SSH or the database failed.

Backup and restore work through the tunnel. `pg_dump` and `pg_restore` connect to a random
port of 127.0.0.1 that leads through it, open only while the tool runs. Meanwhile other users
and programs of the computer can connect to that port and reach the database server as the SSH
server would, so the server's own authentication is what stops them: a server that trusts the
SSH server without a password is exposed for that long. The SSL mode and the host name the
certificate must name are those of the connection. MySQL's tools cannot do that for
**Verify identity**, so it is refused for backup and restore through a tunnel.

Every engine has a name, an environment (**Development**, Staging or Production), a
read-only option and an SSH tunnel (host, port 22, user, and a private key file, `ssh-agent` or a password). Passwords go to
the system password store.

| Engine | Port | Fields | Options (default first) |
|---|---|---|---|
| PostgreSQL | 5432 | host, database (`postgres`), user, password | SSL: Prefer, Off, Require, Verify full |
| MySQL | 3306 | host, database, user, password | SSL: Prefer, Off, Require, Verify identity |
| SQL Server | 1433 | server, instance name, database (`master`), user, password | Authentication: SQL Server (Windows and Microsoft Entra ID are planned). Encryption: Mandatory, Optional, Strict; Trust server certificate |
| Oracle | 1521 | host, service name or SID (`ORCL`), wallet folder, user, password | Connect by: Service name, SID, TNS. Role: Default, SYSDBA, SYSOPER |
| MongoDB | 27017 | connection string (optional), host, auth database (`admin`), replica set, user, password | TLS: Off, On |
| Redis | 6379 | host, database number (`0`), user (optional), password, Sentinel master name (`mymaster`) | Mode: Standalone, Sentinel, Cluster. TLS: Off, On |
| Cassandra | 9042 | contact points, local datacenter (`datacenter1`), keyspace, user, password | TLS: Off, On |

Actions: **Test connection** (success, or the address that did not answer and what to check),
**Save and connect**, **Cancel**.

The SSL modes mean the same for PostgreSQL and MySQL: Prefer and Require encrypt without
checking the certificate, Prefer also connects without encryption when the server offers none,
and Verify full or Verify identity checks the certificate and the host name against the
system's trusted authorities. Through an SSH tunnel, a MySQL connection goes through a port of
127.0.0.1 that accepts that one connection and then closes.

For Redis, **TLS** On encrypts and checks the certificate and the host name against the
system's trusted authorities; there is no way to skip the check or to name an authority of your
own. The user is optional (an ACL user), and so is the password. See [Keys](#keys-redis) for
**Sentinel** and **Cluster**.

Editing keeps the engine fixed. An empty password keeps the stored one. A stored password is
only reused for the host, port, user and SSH tunnel (host, port, user, way of signing in) it
was saved for. An SSH password is only reused for the SSH host, port and user it was saved
for.

For Oracle, **Connect by** says what the field below it holds: a service name, a SID, or a
TNS name, which may also be a whole connect descriptor. A TNS name is looked up in the
`tnsnames.ora` of the wallet folder, or else of `TNS_ADMIN`, and gives the host, port and
protocol, so those fields are hidden. SSL **On** (`tcps`) always checks the server's
certificate and host name, against the public certificate authorities and the certificates of
the wallet's `ewallet.pem`. A wallet whose private key is encrypted (mutual TLS with a wallet
password) is not supported yet. Over TLS a query cannot be cancelled and an SSH tunnel cannot
be used, and the same holds for a TNS name with more than one address. The default role signs
in normally; `SYS` needs **SYSDBA** or **SYSOPER**.

For SQL Server, Optional encrypts the sign-in and, unless the server requires more, nothing
else, without checking the certificate. Mandatory encrypts and checks the certificate unless
**Trust server certificate** is on. Strict (TDS 8.0, SQL Server 2022) always checks it. With
an instance name, the server's SQL Browser gives the port and the Port field is not used; a
named instance cannot be reached through an SSH tunnel.

### Connection menu

**Done.** Each connection has a ⋯ menu, also on right-click: **Edit connection**,
**Duplicate**, **Disconnect**, **Delete connection**. The implementation adds **Refresh**.

Deleting says what is lost and what is kept: Teiú Studio forgets the connection and its
saved password, AI assistants lose access, the database is not touched, and saved queries and
history stay. A production connection requires typing its name.

A connection that fails (`Offline`) shows the server's error, a hint, **Retry** and
**Edit connection**.

## Object browser

**Partial.**

- The tree starts at the connections. Only the current one opens by default, and what is
  open is remembered. No connection is opened at startup: its nodes come back when it is.
- Each connection remembers the database last picked. If it cannot be opened, the saved one
  is used.
- Folders use the icon of their contents in `muted`, with a count; objects take `accent`,
  `string` or `text`. Primary key columns use the key icon.
- Children load when a node opens.

**Object tabs (PostgreSQL).** Clicking a table, view, materialized view, function, sequence
or type opens it in a tab beside the query tabs; opening it again selects that tab. Clicking a
column of a table opens it on **Columns**. The tab shows the name and kind, **New query**,
**Edit data** (tables, opens the table editor) and the sub-tabs:

| Kind | Sub-tabs |
|---|---|
| Table | Data, Columns, Indexes, Definition |
| View, materialized view | Data, Definition |
| Function, sequence, type | Definition |

- **Data** is read in a read-only transaction, every row of it.
- **Columns** and **Indexes** read what the table structure view reads.
- **Definition** is written from the catalog. A table's has its columns, constraints and
  indexes; triggers, grants, comments and ownership are left out.
- **New query** puts a query on the object in a new editor tab and does not run it.
- The menu of an object (**⋯** or right-click) has View data, View columns, View definition,
  New query, Copy name, Export SQL dump… and Drop….
- **Drop…** shows the statement, written by the server with every name quoted, and asks first,
  in production with the connection name. It runs without `CASCADE`, in a transaction of its
  own, and is recorded in the history. A read-only session refuses it.
- **Export SQL** and **Export SQL dump…** open the [SQL dump](#sql-dump-dumpsql) with only that
  table selected. They work for tables; for the other kinds they are disabled, since the dump
  chooses tables.

**Filter objects** shows the objects whose name matches, with the nodes above them. It searches
what has been loaded since the connection was opened or refreshed, and asks the server nothing.

Other engines have no object tabs or object menu yet: their tables open the table editor, as
before. The filter works on every engine.

PostgreSQL hierarchy:

```
connection
├── Databases
│   └── database
│       ├── Schemas
│       │   └── schema
│       │       ├── Tables → table → Columns, Constraints, Indexes, Triggers
│       │       ├── Views
│       │       ├── Materialized views
│       │       ├── Functions
│       │       ├── Sequences
│       │       └── Types
│       └── Extensions
├── Login/Group roles
└── Tablespaces
```

Other engines show their own objects: stored procedures (MySQL, SQL Server), collections,
views, indexes and users (MongoDB), databases with key prefixes (Redis), and keyspaces with
tables, materialized views, user types, functions and roles (Cassandra).

**Cassandra (Done):** see [Cassandra](#cassandra).

**MySQL (Done):** its databases are the schemas.

```
connection
├── Databases
│   └── database
│       ├── Tables → table → Columns, Constraints, Indexes, Triggers
│       ├── Views
│       ├── Stored procedures
│       ├── Functions
│       └── Events
└── Users
```

The server's own databases are left out, and Users lists the accounts the user may see. A table
opens in the table editor.

**Database selector (Done, not in the design):** the top bar picks which database of the
server the editor runs on. Switching opens a new session, clears the results and returns
production to read-only. If the database cannot be opened, the current one stays.

## SQL workspace

Screens `Main`, `Autocomplete`, `Running`, `QueryError`, `NoRows`, `Search`.

### Editor

**Done**.

- Document tabs with a `+` for a new query (`⌘/Ctrl T`), line numbers and SQL highlighting.
  Each tab keeps its selection and undo history while another tab or screen is shown.
- **Save** and `⌘/Ctrl S` keep the whole tab as a saved query with a name, folder and
  connection (the form is not in the design). Saving the same tab again replaces the query.
- Toolbar: **Format** and **Run**. `⌘/Ctrl Enter` runs the selection, or the whole editor.
- **Format** (`⌘/Ctrl Shift F`) formats the selection, or the whole editor, as one undoable
  edit, with the keyword case and indentation chosen in Settings. A script that cannot be
  formatted without changing its meaning stays unchanged. MySQL is read with its default
  `sql_mode` (a backslash escapes inside quotes). On MySQL only words reserved before version
  8.0 change case, plus `end` closing a `CASE` and `offset` after a `LIMIT`, since other words
  may be case-sensitive table names. A script with `DELIMITER` or a name that starts with a
  digit stays unchanged. On Oracle only reserved words change case, lines with only `/` stay as
  written, and a script with PL/SQL, a SQL*Plus command, a `&` variable or anything the layout
  would split, such as `1.5d`, stays unchanged. On SQL Server only the reserved keywords change case, each batch is
  formatted on its own and the `GO` lines stay as written. A script with a `sqlcmd` command or
  variable, a money literal, a line that starts
  with `go` without being a separator or a blank that is not ASCII stays unchanged.
- Suggestions show name and type: the data type for a column, and otherwise Table, View, Schema
  or Keyword. Arrows choose, Enter or Tab inserts, Esc closes, `Ctrl Space` reopens.
- The divider between editor and results can be dragged or moved with the arrow keys, and
  double-click resets it. The results pane can be maximized or hidden.
- Tab accepts the shown suggestion, and otherwise indents. To move the focus out, press `Esc`
  and then Tab (or Shift Tab), or switch Tab back to focus with `Ctrl M` (`Shift Alt M` on macOS).

### Read-only code

**Done**. The definition of an object, the planner's statement and suggested SQL, the
destructive-statement and drop confirmations, the AI access approval dialog, the profiler's
setup code, the review and Add column SQL, MongoDB documents shown or reviewed as text, and
Redis strings that hold JSON are highlighted with the editor's grammar for the engine. The
text is only colored: every character stays as it is. In a confirmation or approval, comments
are not dimmed, because some are run (MySQL `/*! … */`). Redis commands, history and home
rows stay plain, as do texts over 100,000 characters.

### No file open

**Done**. Screen `EmptyEditor`. With every tab closed the editor shows the mascot, **No file
open**, **New query** with its shortcut, **Open file…** and the recent files; the results are
hidden. There is no tab bar and no **+** there: **New query** does that. The design's wording is used: issue #107 says "No SQL file open".

- **Recent files** are the last 10 files opened by any means, newest first, the same for every
  connection. Only their paths are kept, in the app's data folder; the full path shows on
  hover. A file that was moved or deleted says so when picked and leaves the list.

### SQL files

**Partial**: the installers were not tried on any system. See also
[Installers and first setup](#installers-and-first-setup). Screens `DropFile` and `DropOpened`.

- A `.sql` file opens in a new tab from **Open file…**, the recent files, a drop on the window,
  or the system. **Nothing in it runs until Run is pressed**, and the usual confirmations
  apply then.
- The installers declare `.sql`. On macOS it is an alternate handler, so another editor stays
  the default; on Windows it is a [choice of the installer](#windows-installer). macOS passes the file as an open event; Windows and Linux pass arguments, and a
  second launch hands them to the running app (release builds only).
- The tab is on the current connection, or on none when there is none. With a MongoDB
  connection, which has no editor, the tab opens with no connection. A connection form stays
  on screen while the file opens behind it.
- No tab is replaced or closed. A file whose tab is unchanged selects that tab.
- Refused with a message: a name that is not `.sql` (also a link to another kind of file), a
  folder, more than 5 MB, or text that is not UTF-8 or has a NUL byte. At most 20 files open at
  once. Larger scripts run from [Import](#import-and-export-transfer).
- On the import screens a dropped file is imported, not opened.
- While `.sql` files are dragged over the window an overlay names them. The design draws the
  name by the pointer; here it is under the card.
- The tab is not tied to the file: **Save** keeps it as a saved query, and nothing is written
  back to disk.
- Only the Rust side reads files. The interface gets contents and names, and can ask again only
  for a path in the recent list.

### Results

**Done**. The Profile tab (not designed) shows what Teiú Studio measured for the tab's last run,
network included: total time, time to the first result, and rows shown or affected. While the
tab has no successful run (none yet, running, not confirmed or failed), the Profile tab says so
instead of showing figures or results.

The History tab lists what was run on the current connection, as in [History](#history-history).

- View tabs: Results, History, Profile. A summary shows rows and time, then **Export**.
- A virtualized grid; `NULL` is distinct from empty text.
- Every row of a result is brought and shown; there is no row limit. The design has a **Row
  limit** setting, left out for that reason. A very large result takes as much memory as it
  needs; **Cancel** stops it. Values longer than 10,000 characters are still cut.
- Cells are selected and copied as in [Select and copy](#select-and-copy), and columns are
  resized as in [Column widths](#column-widths).

| State | What the user sees |
|---|---|
| Idle | "Press Run". |
| Running | Elapsed time and **Cancel query**. |
| Cancelled | "Query cancelled. Nothing was changed." |
| Error | The server's message with its line, and a suggestion when there is one. |
| No rows | "The query ran, and no rows matched." |
| Changed rows | The number of rows affected. |
| Blocked | "Blocked: this connection is read-only", with how to enable writing. |
| Not connected | The connection error and its hint. |

The design says "Nothing was changed" after a cancel. That is only true for a single
statement outside a transaction: earlier statements of a script may already be committed.

### Select and copy

**Done** in the results grid and in the table editor's data, not yet tried in the native
window.

- A click selects a cell and a drag selects a block. Shift+click extends the block,
  `⌘/Ctrl` click adds to the selection, and a click outside the grid or Esc clears it.
- A click on a column header selects the column, with the same Shift and `⌘/Ctrl`. A click
  on the **change** column selects the row.
- Arrows move, Shift+arrows extend, `⌘/Ctrl A` selects all, Shift+Space selects the row and
  `⌘/Ctrl Space` the column.
- A bar shows how many cells are selected, with **Copy**. The context menu has **Copy**,
  **Copy with headers**, **Copy as CSV**, **Copy as JSON**, **Select row** and **Select
  column**.
- What is copied comes from the loaded data, rows off screen included, in the order of the
  grid. Sorting, filtering, reloading or running again drops the selection.
- **Copy** and `⌘/Ctrl C` write tab-separated text for a spreadsheet. A single cell is its
  value as it is. In a block, a value with a tab or a line break, or starting with `"`, is
  quoted and stays whole (the design turns tabs and line breaks into spaces, which changes
  the value).
- `NULL` is an empty field and empty text is `""`, in tab-separated text and in CSV, as in the
  [CSV export](#import-and-export-transfer). In JSON they are `null` and `""`, and the text
  "NULL" stays a string.
- CSV values that a spreadsheet would run as a formula get a leading `'`, as the export does
  by default. **Copy** and **Copy with headers** keep every value as it is, so a spreadsheet
  may read one that starts with `=` as a formula.
- Where a selection made with `⌘/Ctrl` leaves holes in the rows and columns it spans, they
  are empty fields, and are left out of JSON.
- The **change** column is never selected or copied. A pending edit is copied as the new
  value, a row pending deletion as it was loaded, and a column of a new row left to the
  server's default as an empty field, left out of JSON.
- A value that arrived cut at 10,000 characters is copied as received, ending in `…`, and the
  bar says how many were.

### Column widths

**Done** in the results grid (also the data of an open object) and in the table editor's data,
not yet tried in the native window.

- Drag the right edge of a column header to resize the column, 56 px at least. Double-click the
  edge to fit the column to its content. The header's tooltip says so.
- With a header focused, Left and Right change the width by 16 px and Enter fits the column.
  Space selects the column.
- Widths are kept while the same columns are shown (new pages, sorting, filtering, reruns),
  until the app is closed.
- Fitting uses every loaded row, those off screen included. In the results grid the width of
  a value is estimated from its characters, and a fitted column is 1200 px at most, so that a
  value cut at 10,000 characters does not make a column that wide (the design has no limit).
- In the table editor the tooltip of a data column also keeps its type.
- The design resizes every table of the workspace. The other tables (the table editor's
  structure, an object's columns and indexes, documents, history, saved queries, the profiler
  and backups) keep their automatic widths.

## Server versions

**Partial**: not tried in the native window. The oldest versions are a proposal to be
confirmed.

The server's version is read on connect. Below the oldest supported one the app still connects,
says so in a message and keeps an **Unsupported server** mark in the top bar. The status bar
shows the server's product and version. What the server cannot do is disabled, saying which
version it needs, and the app refuses it too. This only ever refuses: read-only sessions and
confirmations work the same on every version. A server that does not say its version is
connected to, and nothing is disabled.

| Engine | Oldest supported | Why that one (vendor policy read on 2026-12-25) | Tried | Not tried |
|---|---|---|---|---|
| PostgreSQL | 15 | [14 had its last release on 2026-11-12](https://www.postgresql.org/support/versioning/) | 14, 15, 17, 19 | 16, 18 |
| MySQL | 8.4 | [8.0 is in Sustaining Support since April 2026](https://www.mysql.com/support/eol-notice.html) | 8.0, 8.4, 9.7 | |
| SQL Server | 2017 | [2016 ended its extended support in 2026](https://learn.microsoft.com/en-us/sql/sql-server/end-of-support/sql-server-end-of-support-overview); 2017 has until 2027 | Azure SQL Edge (15.0) only | SQL Server itself: 2017 to 2025 |
| Oracle | 19c | The oldest long-term release still in [Lifetime Support](https://www.oracle.com/assets/lifetime-support-technology-069183.pdf) | 23.26 | 19c, 21c |
| MongoDB | 7.0 | [6.0 ended in July 2025](https://www.mongodb.com/legal/support-policy/lifecycles); 7.0 has until August 2027 | 7.0, 8.3, 9.0 | 8.0 |
| Redis | 6.2 | [The oldest version still maintained](https://redis.io/docs/latest/operate/oss_and_stack/install/version-mgmt/), until April 2027 | 6.2, 7 (the sample server), 8.12 | |
| Cassandra | 4.0 | [The oldest series still maintained](https://cassandra.apache.org/_/download.html) | 4.0, 5.0 | 4.1 |

"Tried" means the automated tests of the engine's drivers ran against that version: tree,
editor, table editor, structure, plan and the rest they cover. The screens were not tried by
hand on each. Azure SQL Database and Managed Instance have no version and are never called old.

Features that need more than the oldest server the app connects to:

| Engine | Feature | Needs | Without it |
|---|---|---|---|
| MySQL | Table structure | 8.0.13 | Disabled |
| MySQL | Query planner | 8.3 | Disabled |
| MySQL | A `vector` column in **Add column** | 9.0 | Refused |
| MySQL | Users and permissions | 8.0 | Refused |
| Oracle | Read-only session kept by the server | 23 | Reads run in read-only transactions ([Safety](#safety)) |

**MariaDB is not supported.** It connects with the unsupported mark. On MariaDB 11.8 the planner,
profiler, table structure and backup are disabled, and users and permissions refused, since each
failed or was not tried. The
editor, the table editor, import and the ER diagram passed their tests, except for: MariaDB
has no `TABLE` or `VALUES ROW` statements or `CAST(… AS JSON)`, some lists of the object tree
(columns, stored routines) differ from MySQL's, a diagram column type reads differently, and
JSON, `enum`, `set` and geometry values did not all survive an SQL insert export. MariaDB is
told apart by its version string.

Backups use client tools of the server's major version or newer
([Downloading the tools](#downloading-the-tools)).

## MySQL

**Partial**, not yet tried in the native window.

Works: connecting (SSL modes and SSH tunnel), the object browser, the editor with highlighting
and completion (names quoted with backquotes), Run, cancel, query timeout
and errors with a line, history, saved queries, command search, **Format**, the query planner, the profiler, backup and restore, the
[table editor and structure](#table-editor-and-structure-table-structure), the
[ER diagram](#er-diagram-diagram), [import](#import-and-export-transfer), export of results and tables as CSV, JSON or
[SQL inserts](#import-and-export-transfer), and the confirmation and read-only rules of
[Safety](#safety).

The planner measures only statements that read; a write gets the estimated plan and is never
run, and it needs MySQL 8.3 or later. The profiler reads `performance_schema` statement
digests. Backup and restore use `mysqldump` and `mysql`, installed on the computer. Replacing
a database is not atomic: a failed restore can leave it partly restored.

The structure needs MySQL 8.0.13 or later. **Add column** writes the type's name from a fixed
list (with its sizes, `unsigned`, `zerofill` or the values of an `enum` or `set`, without
backslashes), the default as a quoted value (between parentheses for text, blob and JSON
columns) and `NULL` or `NOT NULL`. It runs on a connection of its own, so it does not join a
transaction of the editor, and gives up after 10 seconds if the table is locked. As MySQL does,
a `NOT NULL` column without a default fills the existing rows with an empty value.

A script is split into statements by the app, so `DELIMITER` works as in the `mysql` client,
and sent one statement at a time. As in that client, a script is not one transaction: the
statements before a failing one stay done. Only a syntax error says its line inside a
statement; other errors give the line where the statement starts. The app turns the
`NO_BACKSLASH_ESCAPES` SQL mode off, and while read-only also `ANSI_QUOTES`. Binary values are
shown in hexadecimal. `LOAD DATA LOCAL` is refused. The query timeout applies to each
statement, and is enforced by asking the server to stop it.

## SQL Server

**Partial.** Connections with SQL Server authentication, the object browser, the editor,
history, saved queries, export (CSV, JSON and SQL inserts),
[table editor and structure](#table-editor-and-structure-table-structure), the ER diagram, the
formatter, safety, [import](#import-and-export-transfer), the
[query planner](#query-planner-plan), the [profiler](#profiler-profiler) and
[backup and restore](#sql-server-1) are done.

The tree shows the server's databases (system ones only when connected to), a **Security**
folder with the logins, and **SQL Server Agent jobs**; a
database has its schemas and users; a schema has tables, views, stored procedures, functions,
sequences, synonyms and types; a table has columns, constraints, indexes and triggers.

The jobs folder lists names only, read from `msdb.dbo.sysjobs_view`: no history, and no
starting or disabling a job. The view shows what the user's role in `msdb` allows: every job to
`sysadmin` and `SQLAgentReaderRole`, their own to the other Agent roles. Without permission to
read it, or on an edition without the Agent (Express, Azure SQL Database, Azure SQL Edge,
Synapse, Fabric), the folder says so in place of the list.

DDL running at the same time can deadlock a read of the catalog (error 1205). The app sends such
a read again, up to three times in all, before reporting it. What the user typed, and anything
inside a transaction, is never sent again.

The editor uses T-SQL highlighting and suggests the columns of the connection's database, with
`dbo` as the default schema. A script runs one batch at a time, split at lines with `GO`
(`GO 5` repeats the batch); `GO` inside a string or comment does not split. Every result set
runs, and the grid shows the last one. It stops at the first batch with an error, whose line is
counted from the start of the script. As in the server, statements after a failed one of the
same batch may still run. Cancel and the query timeout stop the running batch.

## Oracle

**Partial.** Connections by service name, SID or TNS name, with a role and an SSH tunnel, the
object browser, the editor, history, saved queries, export (CSV, JSON and SQL inserts),
[table editor and structure](#table-editor-and-structure-table-structure), the
[ER diagram](#er-diagram-diagram), the formatter, [import](#import-and-export-transfer),
the [planner](#query-planner-plan), the [profiler](#profiler-profiler) and safety are done.
[Backup and restore](#oracle-1) are not offered. It needs no Oracle client
libraries. The driver, Oracle's own `oracledb`, is a beta. Tested against Oracle Database 23ai
Free; the driver supports 12 and later, which has not been tried.

The tree shows schemas and users. A schema has tables, views, materialized views, stored
procedures, functions, packages, sequences, synonyms, types and triggers; a table has columns,
constraints, indexes and triggers. There is one database to a connection, so the database
selector only names it.

The editor uses PL/SQL highlighting and suggests the columns of the schemas that are not
Oracle's own, with the user's schema as the default. A script runs one statement at a time,
split at `;` and at lines with only `/`. PL/SQL (blocks, and `CREATE` of a function,
procedure, package, trigger or type) ends only at such a line or at the end of the script. It
stops at the first statement that fails, with its line; an object that is created with
compilation errors is reported as an error. `DBMS_OUTPUT` and bind variables are not supported,
nor are SQL*Plus commands.

As in Oracle's own tools, nothing is committed on its own: changes stay in the editor's
transaction until `COMMIT` or `ROLLBACK`, and are lost when the connection closes. A
connection with an open transaction is not closed for being idle. A query stops at the row
limit without reading the rest. Cancel and the query timeout interrupt the running statement.
Dates and timestamps are shown as `YYYY-MM-DD HH:MM:SS`, and types that cannot be shown, such
as objects and nested cursors, by their type name. A time zone is not shown as written.

## Cassandra

**Partial**: not tried in the native window, and TLS has not been tried against a server.
Profiler and backup are not available.

**Connections.** Contact points are separated by commas and share the port. The keyspace and
the user may be left empty. Requests use consistency `LOCAL_ONE`, and only nodes of the local
datacenter; an empty datacenter means any. TLS **On** checks the certificate against the
system's trusted authorities; it must name the address of its node or a contact point. There
is no option to skip the check. The driver reaches every node at the address the cluster
tells, so those must be reachable from this computer.

Through an SSH tunnel only the first contact point is used: it coordinates every request, so
the other nodes are not contacted directly and nothing fails over to them. The tunnel ends
in a port of 127.0.0.1 that stays open while connected, so other programs of this computer can
reach the server through it, and only the server's authentication stops them. TLS then
accepts only a certificate that names a contact point.

**Tree.** Keyspaces (the server's own are left out, unless connected to) with tables (columns,
key columns first, and indexes), materialized views, user types and functions; and roles,
listed with `LIST ROLES`. The database selector picks the keyspace.

**CQL editor.** The SQL workspace with CQL highlighting and completion. Under the editor,
the partition and clustering keys of the first table the script names (the design has a
one-line field). A script runs one statement at a time, a batch as one, and stops at the
first that fails; what ran before stays done. Cassandra does not say how many rows a write
changed. **Cancel** and the query timeout stop waiting only: the server may still apply the
statement. History, saved queries and command search work.

**Format.** As in the editor of the other engines, keeping names, strings, UUIDs, durations and
collection types as written. What it cannot read is left as it is.

**Query planner.** Cassandra has no query plan, so **Run and trace** runs the statement with
tracing and lists the events of the trace, each with the time since the one before on the same
node, those of other nodes than the coordinator indented. Only one `SELECT` is traced, since a
trace runs the statement and a write cannot be rolled back; read-only connections can trace.
The first 1,000 rows are read. No index is suggested.

**Table data.** The table editor, opened from the tree. The filter is a CQL condition. The app
never adds `ALLOW FILTERING`: the server's refusal is shown, and it can be typed at the end of
the filter, knowing it reads the whole table. Rows come in the cluster's order. At most 1,000.

- Every table has a primary key. Its values cannot be changed for a row that exists: delete the
  row and add another. Static columns and counters are read-only, and a counter table cannot be
  edited at all. A row that holds only static values cannot be changed here.
- There is no transaction, and the review shows the statements without `BEGIN` or `COMMIT`.
  Each is a lightweight transaction of its own, run in order: a new row is added with
  `IF NOT EXISTS`, so it never replaces one, and an update or delete applies only `IF` the
  regular columns it compares still hold what was loaded.
- When one fails, those before it stay applied. The screen says how many, keeps the others
  pending and loads the rows again. A timeout may leave the failed one applied too, and the
  message says so.
- A changed value is written without a time-to-live, so it no longer expires with its row.
  Setting a value to `NULL` and deleting a row leave tombstones. In a new row, a `NULL` is left
  out.
- A row whose compared values were all `NULL` is first read, and then updated: a row deleted
  between the two would be created again.
- Values other than text, dates, times and addresses are typed as CQL writes them, such as
  `{'a', 'b'}`, and anything that is not one CQL literal is refused.

**Structure.** Columns with their type and whether they are of the partition or clustering key,
and indexes with their column. **Add column** takes a name and one CQL type only: Cassandra has
no default and no `NOT NULL`.

**Diagram.** The tables of the keyspace picked in the top bar, without materialized views.
Cassandra has no foreign keys, so there are no lines. `↑` and `↓` give the order of a
clustering column.

**Import.** CSV, JSON, or a CQL file (`.cql` or `.sql`). Each write is separate: a failure or
**Cancel** keeps what ran before, and the message says how many.

- CSV and JSON rows are inserted with `IF NOT EXISTS`, so a row whose key exists stops the
  import instead of being replaced. Every value is checked before the first row is written.
  An empty CSV field leaves the column out. Collections and user types are written as CQL
  writes them, not as nested JSON.
- A script's statements that write are confirmed first, since none can be undone. They run as
  written, so an `INSERT` or `UPDATE` replaces values. `USE` is refused: name the keyspace in
  each statement.
- Counter tables are not imported into. Read-only connections cannot import.

**Export.** CSV and JSON of results and tables, and **CQL inserts** of a whole table (not of a
result, whose types are gone). Each `INSERT` names the columns that hold a value, so that
replaying it leaves no tombstone, and writes every value as a literal that the server reads back
unchanged. Replaying over existing rows replaces their values and keeps those the file leaves
out. Counter tables and materialized views are refused.

**Backup** is not offered, because it could not be faithful: CQL inserts lose the time-to-live
and write time of every value, cannot restore counters, and reading a table is not a snapshot.
Use `nodetool snapshot` on the servers.

**Profiler** is not offered: the server keeps no statistics per statement. Its virtual tables
show queries while they run and latencies per table, and slow queries go to a log file.

## Safety

**Done.** A change to this section needs tests.

### Risky statements

`DROP` (including dropping a column), `TRUNCATE`, and `DELETE` or `UPDATE` without `WHERE`
stop for confirmation. A script that cannot be parsed but names one of these commands also
stops. The dialog names the statement, the database and, when the server has an estimate,
the number of rows. In production the user types the connection name to continue.

A `MERGE` that deletes, and a column type change with `USING`, are confirmed too, as is
MySQL's `REPLACE`, which deletes the rows it collides with. So are dropping a partition,
MariaDB's `CREATE OR REPLACE TABLE`, and a MySQL script with `PREPARE` or `EXECUTE IMMEDIATE`
that has a destructive command in a string. A MySQL script is checked one
statement at a time, split as it will run. A statement the parser cannot read, such as an
`UPDATE` of a list of tables or one with an executable comment, asks when it may destroy data.

In CQL every `DELETE` is confirmed, in a batch too: its `WHERE` can take a whole partition, and
the text does not tell. So are `DROP`, `TRUNCATE` and `ALTER … DROP`. No row count is estimated.

The check reads the script's text: it does not see inside functions, procedures or `DO` blocks.
It guards against mistakes, not against intent.

### Production and read-only

- Production connections open read-only, with a banner and **Enable writing** for the
  current session.
- A connection marked read-only never offers writing.
- While read-only, each PostgreSQL script runs inside a read-only transaction that it cannot leave:
  transaction commands (`BEGIN`, `COMMIT`, `ROLLBACK`…) are refused, and writing cannot be
  disabled while a transaction is open. This does not stop what a role can do outside the
  database, such as `COPY … TO PROGRAM`. The real guarantee is a database user without write
  permission.
- While read-only, MySQL only runs `SELECT`, `SHOW`, `DESCRIBE`, `EXPLAIN`, `WITH`, `TABLE`,
  `VALUES` and `USE`. A script with anything else, an executable comment or `INTO OUTFILE` is
  refused before any of it runs. Each statement is first prepared, so the server takes one
  command only, and runs in a `START TRANSACTION READ ONLY` of its own, which also stops what a
  function would write. `CALL` and `SET` are refused. Outside this are the server's loadable
  functions and what a function may change with privileges beyond tables, such as
  `SET GLOBAL`. The real guarantee is again a database user without write permission.

- Cassandra has no read-only session or transaction. While read-only, every statement of a
  script is checked before any runs, and only `SELECT`, `USE`, `LIST` and `DESCRIBE` run:
  writes, batches, schema and permission changes are refused. The protocol takes one statement
  per request. The real guarantee is a role with only `SELECT` permission.
- SQL Server has no read-only session or transaction. While read-only, every batch of a script
  is checked before any runs: it must be queries (`SELECT`, `WITH`) or `USE`, begin again as
  one after each `;`, and name no command that writes, changes the session or reaches another
  server anywhere outside strings, quoted names and comments, since T-SQL needs no `;`.
  `SELECT … INTO`, `NEXT VALUE FOR`, `EXEC`, `SET`, `DECLARE`, transaction commands and
  `OPENQUERY`/`OPENROWSET` are among those refused, and so are characters the server might read
  otherwise (unusual blanks, letters outside Latin-1 in unquoted names, unfinished strings or
  comments). A column named after such a command, such as `get`, must be bracketed. Each batch
  also runs inside a transaction that is always rolled back. Disabling writing opens a new
  connection.
- Outside this are what a rollback cannot undo and a query can still reach: CLR functions with
  external access, and reads that take locks while they run. It is a guard against mistakes and
  casual attempts, not proof. The real guarantee is a login with only read permission.

- While read-only, Oracle only runs queries (`SELECT` and `WITH`), and a script with anything
  else is refused before any of it runs. `FOR UPDATE`, `NEXTVAL`, database links (`@`), PL/SQL
  in `WITH`, any `DBMS_` or `UTL_` name and any call that is not to a listed built-in function
  are refused. Because a function without arguments is called like a column is named, and views
  and virtual columns can call one, the names in a query are also looked up in the dictionary,
  through synonyms and views, and it is refused if they lead to a function, procedure or
  package of a user, or over a database link. A column with the name of such a function is
  refused too.
- The server enforces it as well. On Oracle 23 and later the session is read-only
  (`ALTER SESSION SET READ_ONLY = TRUE`), which also stops autonomous transactions and DDL,
  including as `SYS`. Older servers have no such session: each query runs in a
  `SET TRANSACTION READ ONLY` that is rolled back, which does **not** stop an autonomous
  transaction and does not bind `SYS`.
- Outside this: code a query runs without naming it, such as a row-level security policy or the
  order method of an object type. On Oracle 23 only code that turns the read-only session off
  itself would write there; on older servers any autonomous code would. External effects that
  are not database writes are not stopped. The real guarantee is a database user with only read
  privileges.

- Redis has no read-only session. Every command, from the keys screen or typed in the
  [console](#redis-console), goes through an allow-list. A command that is not on it is never
  sent, whatever the connection allows, among them `KEYS`, `FLUSHDB`, `FLUSHALL`, `AUTH`,
  `SELECT`, scripts and functions, `CONFIG SET`, `ACL LIST` and `ACL SETUSER`, `MODULE`,
  `DEBUG`, `SORT`, `RESTORE`, `MIGRATE`, blocking commands, subscriptions and `MONITOR`.
  `CONFIG GET` reads only a few settings that hold no password or path. A read-only or
  production connection also sends none that writes. The real guarantee is again an ACL user
  without write permission.
- In the console these are confirmed, with the connection name in production: commands that
  remove data (`DEL`, `UNLINK`, `HDEL`, `SREM`, `ZREM`, the pops, `LREM`, `LTRIM`, `XDEL`,
  `XTRIM`, `XADD` with `MAXLEN` or `MINID`, an expiry of zero or less, or at a fixed time),
  and those that replace another key (`RENAME`, `COPY … REPLACE`, `BITOP` and the `…STORE`
  commands). `SET` and `HSET` over an existing key are not confirmed.

For Oracle, `DROP`, `TRUNCATE`, `PURGE`, a `DELETE` or `UPDATE` without `WHERE`, a `MERGE`
that deletes, dropping or truncating part of a table, and a PL/SQL block or `CALL` that names
a destructive command, in code or in a string, are confirmed. Procedures are not looked into.

For SQL Server, `DROP`, `TRUNCATE`, a `DELETE` or `UPDATE` without `WHERE`, a `MERGE` that
deletes, `RESTORE`, and dynamic SQL whose text names a destructive command are confirmed. A
statement ends at `;` or where the next one begins. Text built at run time, such as
`'DR' + 'OP'`, is not seen.

For MongoDB there is no read-only session on the server. The app has no way to run a command,
an aggregation or a script of the user's. What it can change (one document at a time, an
import, an index, the profiler's level, a restore) is refused while read-only. A filter or
projection with `$where`, `$function`, `$accumulator`, `$out` or `$merge` is always refused.
Deleting a document and dropping an index ask for confirmation, and in production the
connection name. System collections are never written. A view may run JavaScript that its own
definition holds. The real guarantee is a database user with only the `read` role.

### Users and permissions (`Users`, `Groups`)

**Done** for PostgreSQL, MySQL, SQL Server and Oracle. What follows is PostgreSQL; the others
differ as said at the end.

- Opened from **Login/Group roles** in the object browser, on the folder or on a role, and from
  the command search. It shows the roles of the server and the tables of the connected database.
- **Users** and **Groups** tabs with a filter. A role that can log in is a user; turning **Can
  log in** on or off moves it between the lists. Built-in `pg_` roles are not listed.
- **Attributes**: Can log in, Superuser, Create databases, Create users, Replication,
  connection limit, expiry date and a new password (**Generate**, **Show**/**Hide**).
- **Members** (groups) and **Member of**, with memberships that would form a loop disabled.
- **Privileges**: SELECT, INSERT, UPDATE and DELETE per table (ordinary, partitioned and
  foreign; partitions follow their parent) of a chosen schema; a header grants or revokes a
  column on all tables. Inherited privileges are locked and name the group or `PUBLIC`, as the
  server grants them (`NOINHERIT` and PostgreSQL 16 membership options included). Other
  privileges are left as they are: column privileges a table `REVOKE` would take are granted
  again. Views, sequences, functions, default privileges and `USAGE` of the schema are not
  shown.
- **New user** and **New group** take lowercase names; existing names of any spelling work.
- Edits accumulate. **Review changes** shows a diff per role and the SQL; **Apply** runs
  exactly the reviewed statements in one transaction. New roles are created before they are
  granted. It is refused if an edited role or table changed on the server since it was loaded,
  and undone if the server only warned instead of granting or revoking.
- **Delete user…** and **Delete group…** are reviewed on their own: choose who receives the
  objects and type the name. The connection's account cannot be deleted, nor lose its login or
  superuser rights. If the role owns something in other databases, they are named and nothing
  runs.
- A read-only connection cannot apply; production needs writing enabled. What the account
  cannot change is disabled, and the server has the last word.
- A new password is kept only in memory until applied. The server receives a SCRAM-SHA-256
  verifier computed by the app (PostgreSQL 10 or newer), masked in the diff, the SQL, the
  history and errors. The server's own statement log records the verifier.

#### MySQL, SQL Server and Oracle

The same screen, review and protections, with what each server has:

- Opened also from the **Users** folders of the tree and SQL Server's **Security > Logins**.
- **MySQL** (8.0 or newer; not MariaDB): accounts `user@host` and roles. Attributes: Can log
  in (account lock), Create users (`CREATE USER` on `*.*`), connection limit and password.
  New roles are `name@%`. A granted role is added to the account's default roles, unless the
  server turns all roles on at login.
- **SQL Server**: **Logins**, **Users** (of the connected database) and **Roles**. A login has
  Can log in (enable or disable), password and server roles. A user is created for a login and
  has database roles and permissions. Server roles cannot be created. Azure SQL Database has
  no **Logins** tab. A deleted user or role hands its schemas and roles to another; database
  users of a deleted login stay without one.
- **Oracle**: users and roles. Attributes: Account unlocked, Can log in (`CREATE SESSION`),
  Create users (`CREATE USER`) and password. New names are uppercase. A user that owns objects
  is not deleted: only `CASCADE` would do it, which destroys them. The account needs to read
  the `DBA_` views. Quotas, profiles and expiry are not shown.
- Privileges are SELECT, INSERT, UPDATE and DELETE on tables. What a wider grant gives is
  locked and names it (`db.*`, `*.*`, `SELECT ON SCHEMA`, `SELECT ANY TABLE`, a fixed role);
  SQL Server's `DENY` shows as denied and locked. Column privileges a table statement would
  change are stated again. The server has the last word on what the account may grant.
- The connection's account cannot be deleted, lose a role, an attribute or a privilege, and
  neither can a role it belongs to (on Oracle, not counting the grant that only lets it manage
  a role it created).
- **SQL Server** applies in one transaction. **MySQL and Oracle commit each statement**: the
  review says so, the SQL has no `BEGIN`, a failure says which statement failed and that the
  ones before it stay applied, and the screen reads the server again.
- These servers take a new password in the statement. The app masks it in the diff, the SQL,
  the history and errors, and drops the server's message about such a statement, keeping its
  code. MySQL rewrites it in its general, slow and binary logs (unless `--log-raw`); SQL
  Server hides it from traces and audits; Oracle hides it from auditing and `V$SQL`, but SQL
  traces may record it. Without encryption it travels readable.

## Other screens

All **Planned**, except saved queries, History, the query planner, the profiler, the table editor and structure, the ER
diagram, command search and where a status is given.

### Saved queries (`Saved`)

**Done.**

Folders with counts, search (name and SQL), **New folder** (its form asks for a name) and **New
query**. A table with name, connection, folder, last run and **Open**, with favorites marked by
a star that toggles them, and a read-only preview of the selected query.

- **Open** shows the tab that already holds the query, or loads it into a new one, on its
  connection if it still exists.
- Last run is updated when a run from the query's tab succeeds, even if the text was edited.
- Queries stay on this computer and survive deleting their connection. A query that may
  contain a password or secret is not saved.
- Renaming and deleting are not designed. The preview's bar has **Rename** and **Delete** for
  the selected query, and a selected folder has **Rename folder** and **Delete folder** under
  the list. Deleting asks first and cannot be undone.
- Deleting a folder keeps its queries, in no folder. A folder cannot take the name of another.
- A renamed query renames its editor tabs. The tabs of a deleted query keep their text, and
  saving one asks for a name, as for a new query.

### History (`History`)

**Done.**

Search and a filter by connection. Each entry has the query, connection, time, duration and
**Open**, which loads the query into a new editor tab on its connection, without running it.
**Clear history** asks first, keeps saved queries and cannot be undone.

- Every script sent to the server by Run, the query planner and the table editor's **Apply**
  and **Add column** is recorded, including failed and cancelled runs. Imports are not. The
  planner's entry is the whole `EXPLAIN (ANALYZE, …)` statement, and **Apply**'s is the
  reviewed statements, without the transaction around them. A script that was never sent is
  not recorded: one waiting for confirmation, one refused because another query is running,
  or an **Apply** or **Add column** on a read-only connection.
- History stays on this computer and is never logged. It keeps the last 1,000 runs; scripts
  over 100 KB are not recorded.
- In a statement that mentions a password, secret, token, key or credential, string literals
  are stored as `<redacted>` and comments are dropped. A secret in a statement with none of
  those words is not detected.
- History survives deleting its connection.

### Query planner (`Plan`)

**Done.** Opens from the rail, the editor's **Explain** button or `⌘/Ctrl E`, for the selected
text or the whole editor. Opening runs nothing. One statement is explained at a time.

**Run EXPLAIN ANALYZE** and **Back to query**. While it runs, the elapsed time and
**Cancel query** are shown. Plan steps are indented as a tree, each with
its time, share of the total and a bar. The selected step explains itself in plain words and
may suggest an index, with **Copy to editor** and the advice to try it on a copy of the data.

`EXPLAIN ANALYZE` executes the statement, so it goes through the same checks as Run: risky
statements are confirmed, and read-only sessions block writes. What the statement changed is
rolled back, though sequences still advance. A script with several
statements is refused, and the statement is sent prepared, so the server runs one command at
most. As with Run, the confirmation does not see inside functions.

An index is suggested only for a sequential scan that discards at least 1,000 rows and 90% of
what it reads, filtered by equalities joined by `AND` or by one range.

With MySQL (8.3 or later) the plan is MySQL's `EXPLAIN FORMAT=JSON`, version 2, read on a
connection of its own, in the database the editor uses. It does not see the editor's
uncommitted changes, temporary tables or session settings.

- Only a statement that reads is measured, with `EXPLAIN ANALYZE` in
  `START TRANSACTION READ ONLY`, so the server refuses writes to tables, those without
  transactions included.
- `INSERT`, `REPLACE`, `UPDATE` and `DELETE` are never run: the estimated plan is shown, with
  the expected rows instead of times, and says so. A read that writes while it runs, such as
  through a function, is estimated too. These need a connection that can write: MySQL refuses
  to explain a write in a read-only transaction, so a read-only one gets an error.
- Statements with executable comments or `INTO OUTFILE`, and other kinds of statement, are
  refused.
- As with Run, loadable functions and what a function may change with privileges beyond
  tables, such as `SET GLOBAL`, are not stopped.
- The index suggestion is for a measured table scan whose filter discards at least 1,000 rows
  and 90% of them, with the same kinds of filter.

With SQL Server the button reads **Show execution plan**, and the plan is the server's XML
showplan, read on a connection of its own, in the database the editor uses. It does not see the
editor's uncommitted changes, temporary tables or session settings. The user needs `SHOWPLAN`
on the database, and the screen says so.

- Every statement is first compiled under `SET SHOWPLAN_XML ON`, which runs nothing.
- It is measured, with `SET STATISTICS XML ON` in a transaction that is rolled back, only if
  the plan is one `SELECT` that a read-only connection could send.
- Anything else (`INSERT`, `UPDATE`, `DELETE`, `MERGE`, `SELECT … INTO`, a query that takes a
  sequence number) keeps the estimated plan, and says it was not run. This works on read-only
  connections too, since nothing runs. Destructive statements are still confirmed.
- The index suggestion is the one SQL Server itself reports as missing, on measured and
  estimated plans alike.

With Oracle the button also reads **Show execution plan**. The plan comes from `EXPLAIN PLAN`,
written to the server's temporary `SYS.PLAN_TABLE$` and rolled back, on a connection of its own.
For a query the server keeps that connection read-only (Oracle 23 and later). It does not see the editor's
uncommitted changes or session settings.

- `EXPLAIN PLAN` runs nothing. A script of several statements, PL/SQL and DDL are refused.
- A query (`SELECT`, `WITH`) that a read-only connection could send is then run to the end,
  with `statistics_level = ALL`, and the measured figures are read from `V$SESSION` and
  `V$SQL_PLAN_STATISTICS_ALL`. A user who may not read them gets the estimated plan, and the
  screen says so.
- `INSERT`, `UPDATE`, `DELETE`, `MERGE` and queries that may run code that writes (a user's
  function, a sequence, `FOR UPDATE`) are never run: the estimated plan is shown.
  Destructive statements are still confirmed. The server only explains a write on a session
  that can write, so a read-only connection gets an error for one.
- Bind variables cannot be given values, so a statement with them is not explained.
- The index suggestion is for a measured full scan that keeps less than a tenth of the rows the
  table's statistics report, discarding at least 1,000, filtered by equalities joined by `AND`
  or by one range.

### Profiler (`Profiler`)

**Done**, not yet tried in the native window. Numbers come from `pg_stat_statements`, for the
current database. When the server does not have it, the screen says so and how to enable it.

- **Cards:** queries per minute and mean latency over the last minute, statements whose mean
  is over 40 ms since the statistics were reset, and connections in use on the whole server.
  The design shows a median, which the statistics cannot give.
- **Chart:** mean latency of each of the last 24 minutes, slow minutes in `danger`. Its
  description for screen readers gives the peak and which minutes were above 40 ms. It only
  covers time while the screen was open and not paused.
- **Pause** stops reading. **Record session** (not designed) compares the statistics at
  Record and at Stop and lists only what ran in between, even if the screen was left. It is
  kept in memory, until discarded, the app closes or another database is profiled.
- **Slowest queries:** the 20 with the highest mean, with calls, mean, max, total rows and
  **Explain**, which copies the query to a new tab and opens the planner. The statistics
  replace constants with `$1`, `$2`…; such a query stays in the editor to be completed.
  A recording has no max, which cannot be told for a period.
  There is no **Explain** for a utility statement (anything that does not start with `SELECT`,
  `WITH`, `INSERT`, `UPDATE`, `DELETE` or `MERGE`, comments aside) nor for a text too long to be
  kept whole, which ends in `…`.
- Figures include what every client ran, except the profiler's own statements. Passwords are
  removed from the statement texts, which are never logged.
- **MySQL** numbers come from the statement digests of `performance_schema`, which the screen
  only reads. When `performance_schema` is off, digests are not being collected or the user may
  not read them, it says so and what to run.
  - The current database is the one the statement ran with as default, whatever tables it
    names. A connection without a database shows the statements of all of them.
  - A user who may read the digests reads those of every user. **rows** is rows sent plus
    rows changed.
  - Statements that no longer fit in the server's digest table are not listed or counted.
  - Values show as `?` and lists as `(...)`. The text is cut by the server at
    `max_digest_length`, ending in `...`.
  - **Explain** appears once the MySQL query planner exists. The **Profile** tab and the slow
    queries of the home screen do not depend on it.
- **SQL Server** numbers come from `sys.dm_exec_query_stats`, grouped by query hash, for the
  current database. It needs `VIEW SERVER STATE`, or `VIEW SERVER PERFORMANCE STATE` since
  SQL Server 2022 (`VIEW DATABASE STATE` on Azure SQL Database); without it the screen says
  what to run.
  - The counters are those of the plans still in the server's cache: a plan that is evicted or
    recompiled, or a restart, takes its figures with it. Only finished executions count.
  - Statements the server does not cache are not listed. At most 5,000 statements, those with
    the most total time, are read.
  - **Explain** strips the parameter declarations; a statement with `@` parameters stays in the
    editor to be completed.

- **Oracle** numbers come from `V$SQLAREA`, for statements run by schemas that are not Oracle's
  own (and the connection's current schema). The user needs `SELECT` on `V$SQLAREA`,
  `V$SESSION` and `V$PARAMETER`; without it the screen shows the grants to ask for. These views
  need no licensed pack.
  - The counters are those of the statements still in the shared pool. A statement that ages
    out, or a restart, takes its figures with it. The server keeps no longest time, so there is
    no **max**. At most 2,000 statements, those with the most total time, are read.
  - **Connections** are user sessions against the `sessions` parameter.
  - **Explain** takes a statement with bind variables to the editor to be completed.

### Table editor and structure (`Table`, `Structure`)

- **Data** (**Done**): a filter, **Add row**, and edits marked as new, edited (showing the old
  value) or deleted. **Review changes** (`DiffReview`, `DiffSplit`) shows the changes before **Apply**.
  - The review covers the table until **Keep editing**. **Diff**, shown first, has one
    collapsible block per changed row, new, modified or deleted, with its lines added and
    removed and the totals in the header, **Unified** or **Side by side**. Long lines wrap.
  - **SQL** shows exactly the statements **Apply** runs, in one transaction.
  - Each column is a `column: value` line, text in quotes so it is not mistaken for `NULL` or a
    number. Text of several lines, and `json` and `jsonb` objects and arrays, are written line
    by line; a JSON value is indented without rewriting its numbers. Unchanged lines away from
    a change are folded, and characters that cannot be seen are written as `⟨U+000D⟩`.
  - Binary values are the hexadecimal the table shows, without quotes. A value that arrived cut
    is marked **value cut**: it cannot be edited, and a deleted row shows only the part loaded.
  - Differences from the design: a new row lists only the columns typed, since the server
    gives the others; it is **new row** in the header until its key is typed; a production
    connection keeps the **Enable writing** bar in the review.
  - A table is opened by clicking it in the tree, switching to its database first.
  - A `json` or `jsonb` value (`JsonTree`, `JsonText`) is a button in its cell that opens a side
    panel with the column, type and row, also with a double click or `Enter`. **Tree** expands,
    edits values and keys (`Enter` keeps, `Esc` undoes), adds and removes; **Text** edits
    freely, with **Format** and **Copy value**. While the text is **Invalid JSON**, with the
    parser's reason, Tree, Format and **Save change** are disabled. **Save change** only adds a
    pending edit, written by **Review changes** and **Apply**.
    - Only what was edited is rewritten: numbers keep every digit and their spelling, keys keep
      their order and repeated keys stay. An edited value is kept in compact form, so the
      spacing of a `json` column is not preserved. A value saved as it was stays untouched.
    - **Set to NULL** is SQL `NULL`; typing `null` is the JSON document.
    - Read-only connections, deleted rows and values that arrived cut (over 10,000 characters)
      can only be read; a cut value only as text. There is no other size limit for the tree.
    - PostgreSQL and MySQL show the selected node's path as an SQL expression, with **Copy path**.
    - Differences from the design: `json` columns have the panel too; a value that cannot be
      edited has no footer; `Esc` closes the panel only while nothing was changed.
  - The filter is a `WHERE` condition, run as one statement in a read-only transaction. Every
    row is read, sorted by primary key; there is no row limit. A very large table takes as much
    memory as it needs, and a read longer than the engine's time limit fails.
  - Only the rows in view are drawn, with the one being edited. Column widths come from the
    values of the whole table (up to 420 px) and do not change while scrolling.
  - Apply runs on a session of its own. Each statement must change exactly one row; otherwise,
    or on any error, everything is rolled back and the edits are kept.
  - Without a primary key the table cannot be edited, rows cannot be added either. Read-only
    connections cannot edit; production needs **Enable writing** to apply.
  - A row is matched by its primary key and by the values loaded for the changed columns (all
    of them for a delete), so a change made by someone else since the load is not overwritten.
  - With MySQL the database is the schema, and in addition:
    - The filter cannot write a file on the server or hold an executable comment. It is stopped
      after 30 seconds.
    - Binary, geometry and bit values are shown and typed in hexadecimal (`0x0A1B`).
    - Apply turns on strict mode, so a value that does not fit is refused instead of cut.
    - A table whose engine cannot undo changes, such as MyISAM, can be read, but its changes
      are refused at **Review changes**. A trigger that writes to such a table is not undone.
    - `FLOAT` values are compared as the rounded text shown, so a change smaller than that
      text shows is not noticed.
    - If the columns of the table changed since the load, nothing is applied until it is
      loaded again.
  - With Oracle, in addition:
    - The filter is checked before anything is sent: one condition, without `;`, a parenthesis
      without its pair, a call of anything but a built-in function, or a name that leads to a
      user's function, as in [Safety](#safety). It runs on a read-only session, for at most 30
      seconds a wait.
    - Virtual, `GENERATED ALWAYS` identity, `LONG`, `XMLTYPE`, `VECTOR`, `ROWID`, `BFILE` and
      object columns are not written. A row holding a `LONG`, object or `BFILE` value cannot be
      deleted here, since it cannot be compared. Invisible columns are not shown.
    - Oracle keeps empty text as `NULL`. Dates are shown and typed as `YYYY-MM-DD HH:MM:SS`,
      time zones are required where the type has one (`WITH LOCAL TIME ZONE` is shown at
      `+00:00`), numbers use a point, binary values are hexadecimal and at most 2,000 bytes
      can be written, as at most 64,000 bytes of text.
    - Text a database character set cannot hold is refused.
    - A row or table locked by another transaction, such as one left open in the editor, is
      waited for 10 seconds, then nothing is applied.
    - The review has no `BEGIN`, which in Oracle opens a PL/SQL block.
    - If the columns of the table changed since the load, nothing is applied until it is
      loaded again.
  - With SQL Server, in addition:
    - SQL Server has no read-only transaction, so the filter is checked before anything is
      sent. It must be one condition: no `;`, no parenthesis without its pair, no second
      statement and no command that writes, even in a subquery. A column named like a command
      is written in brackets. The read is then rolled back, after at most 30 seconds. A CLR
      function with outside access that the filter calls is not undone.
    - Identity, computed, `rowversion` and period columns are not written, nor are
      `sql_variant`, `geometry`, `geography` and `vector` values.
    - Binary values are shown and typed in hexadecimal (`0x0A1B`).
    - A value the server would turn into another is refused: text in a number, an empty date,
      or characters a `varchar` column cannot hold.
    - A trigger that ends the transaction cannot be undone: apply stops and says so. What a
      trigger writes is not limited to the edited row.
    - If the columns of the table changed since the load, nothing is applied until it is
      loaded again.
- **Structure** (**Done**): columns with type, nullability, default and key, indexes with their columns
  and uniqueness, and **Add column**.
  - A column is marked unique only when it is unique by itself; composite keys show in Indexes.
  - The form (not in the design) takes a name, a type, a default value and nullability. The
    default is a value, not an expression. The SQL is shown before **Apply**.
  - The type must be one type name, without quotes or constraints. Read-only connections cannot
    add columns; production needs **Enable writing** to apply.
  - With SQL Server the type must be a system type, the default of a binary column is typed
    in hexadecimal, and a default also fills the rows already there (`WITH VALUES`). A
    default that does not fit the type is refused. The statement gives up after 10 seconds if
    the table is locked.
  - With Oracle the type must be a built-in type, and a name typed in lower case is created in
    upper case, as Oracle reads it unquoted. A default that does not fit the type is refused,
    and fills the rows already there. The statement waits 10 seconds for a locked table, and
    Oracle commits it at once.

### ER diagram (`Diagram`)

**Done.**

One schema at a time: a box per table with columns, types and PK/FK marks, lines for foreign
keys, **Auto arrange** and **Export PNG**. It opens from the rail, with a schema selector, or
as the **Diagram** view of a table, which points that table out.

MySQL has no schemas below a database, so the diagram from the rail is of the current database,
picked in the top bar, with no schema selector. A connection without a database asks for one.
The **Diagram** view of a table comes with the MySQL table screen, which is not available yet.

On SQL Server the schema selector starts at `dbo`, and on Oracle at the user's own schema.

- Tables can be dragged; **Auto arrange** puts them back, referenced tables to the left.
  Positions are not remembered after leaving the screen.
- Zoom goes from 25% to 200%; larger schemas are scrolled.
- Partitions are shown as their parent table. Views are left out. A foreign key to another
  schema (in MySQL, another database) keeps its **FK** mark but has no line.
- The PNG holds the whole schema in the current theme and arrangement, at up to twice the
  size on screen. The save dialog chooses where it goes.

### Import and export (`Transfer`)

**Done**, not yet tried in the native window.

- **Import** CSV, JSON or SQL into a table, by drag and drop or **Choose file**.
  - **Into table** lists tables, not views or materialized views.
  - Choosing or dropping a file only picks it; **Import file** starts. UTF-8, up to 100 MB.
  - It runs in one transaction on a session of its own: an error or **Cancel** keeps nothing,
    except where MySQL cannot (below).
  - CSV: comma separated, the first line names the columns, an empty field is `NULL` and `""`
    is empty text. A `'` added by the export's formula protection is imported as it is.
  - JSON: an array of objects. A missing key takes the column's default. Nested values are
    sent as JSON text, which array columns do not accept.
  - SQL: the file names its own tables, so **Into table** does not apply. Destructive
    statements are confirmed as in the editor. Transaction control (`BEGIN`, `COMMIT`,
    `ROLLBACK`, `SAVEPOINT`…), `COPY` and psql commands are refused before anything runs, so
    a plain `pg_dump` file must be made with `--inserts`, without `\` commands.
  - MySQL: a script may use `DELIMITER`. Transaction control, `SET autocommit`,
    `LOAD DATA LOCAL` and `mysql` client commands are refused. Statements that are not known
    to be undone by a rollback (such as `CREATE`, `ALTER`, `DROP`, `LOCK TABLES`, `CALL`,
    `SET GLOBAL` and executable comments, which `mysqldump` files have) and writes to tables
    without transactions, such as MyISAM, are confirmed first. A failure after them says that
    part of the file stayed, and up to which statement was committed. CSV and JSON are refused
    for a table without transactions; `true` and `false` go into boolean columns as 1 and 0,
    and binary and bit columns take hexadecimal (`0x…`).
  - SQL Server: a script runs batch by batch, split at `GO` (`GO 5` repeats), with
    `XACT_ABORT` on. Transaction control, `SET XACT_ABORT OFF`, `IMPLICIT_TRANSACTIONS`,
    `NOEXEC`, `PARSEONLY`, `FMTONLY`, `SHOWPLAN` and `sqlcmd` commands are refused; the body of
    a procedure, function or trigger being created is not checked for them. DDL is rolled back
    with the rest. Batches that call a procedure or run text, reach another server, run `DBCC`
    or take a sequence number are confirmed first, since a rollback may not undo them. If the
    file ends the transaction anyway, from inside dynamic text, the import stops and says that
    part may have been kept. Sequence and identity numbers taken are never returned. CSV and
    JSON values are converted by the server, with dates read as year-month-day; binary columns
    take hexadecimal (`0x…`); identity columns named by the file get its values; empty text
    is refused for columns that are not text, and so are characters a `varchar` column cannot
    store.
  - Oracle: a script runs statement by statement, split as in the editor. `COMMIT`, `ROLLBACK`,
    `SAVEPOINT`, `SET TRANSACTION`, `SET CONSTRAINT` and SQL*Plus commands (`SET DEFINE`,
    `PROMPT`, `REM`, `@file`…) are refused. Statements a rollback may not undo are confirmed
    first: DDL, which commits before and after it runs, PL/SQL blocks and `CALL`, anything
    else that is not a query or a write of rows, and any use of `NEXTVAL`. When the file
    commits, the import goes on and a later failure says up to which statement it may have
    been kept. A commit is seen by the transaction's id; an autonomous transaction is not. CSV
    and JSON rows are all or nothing. Dates and timestamps are read as
    `YYYY-MM-DD[ HH:MI:SS[.F]]` (or with `T`), numbers with a `.`; `RAW` and `BLOB` take
    hexadecimal; `true` and `false` go into `NUMBER` columns as 1 and 0. Oracle has no empty
    text, so `""` is imported as `NULL`. A cancel on a TLS connection takes effect only between
    statements or batches.
  - Read-only connections cannot import; production needs **Enable writing**.
  - Imports are not recorded in the history. Column mapping and preview are not designed.
- **Export** query results or a table as CSV, JSON or SQL inserts, with optional column
  names.
  - **Export** in the results bar opens this screen with the current result selected.
  - A query result is exported from the rows kept; the query is never run again. A result
    holding values cut at 10,000 characters says so first.
  - A table or view is read whole, in a read-only transaction of its own.
  - `NULL` in CSV is an empty field and empty text is `""`. JSON and SQL keep every value as
    the server's text (JSON strings, SQL literals) or `null`/`NULL`.
  - CSV values that a spreadsheet would run as a formula get a leading `'`, unless
    **Protect spreadsheet formulas** is turned off.
  - The file replaces an existing one only when complete.
  - MySQL's SQL inserts use backquotes. They replay the same under any `sql_mode`: text with a
    backslash or a control character is written as `_utf8mb4 X'…'`, and binary and `BIT`
    values as `X'…'`. The file starts with `SET NAMES utf8mb4`.
  - A MySQL table also sets `sql_mode` (strict, and keeping a 0 in `AUTO_INCREMENT`) and, when
    it has `TIMESTAMP` columns, the time zone to UTC, and puts both back at the end. Generated
    columns are left out and invisible ones included, so such a table needs column names.
    `FLOAT` values are read in full. Foreign keys stay checked: rows of a self-referencing
    table may need reordering.
  - A MySQL query result holds what the grid got: `FLOAT` values are rounded as shown, times
    are in the editor session's time zone, and a binary value that was cut refuses the export.

  - SQL Server's SQL inserts use brackets and `N'…'` strings. Text with a line break, another
    control character or `$(` is written as `CAST(0x… AS nvarchar(max))` (its UTF-16 bytes), and
    binary values as `0x…`. The file starts with `SET DATEFORMAT ymd`, which stays set in the
    session that replays it, and has a `GO` every 1,000 rows.
  - A SQL Server table with an identity column turns `IDENTITY_INSERT` on and off again.
    Computed, `rowversion` and period columns are left out, so such a table, like one with an
    identity column, needs column names. A table with a `sql_variant` column is refused.
  - Oracle's SQL inserts replay the same whatever the session's NLS settings and time zone:
    dates and timestamps go through `TO_DATE` and `TO_TIMESTAMP` with their format, control
    characters and `&` are written as `CHR` or `UNISTR`, long text as joined `TO_CLOB` parts,
    and large object, binary or `LONG` values too long for a literal through a PL/SQL block
    ended by `/` (at most 1 MB, and 32,000 bytes for `LONG` and `LONG RAW`). Virtual columns are left out and invisible ones included,
    so such a table needs column names. A table with a `GENERATED ALWAYS` identity, object or
    `BFILE` column is refused. Nothing is committed by the file.
  - An Oracle query result is written by the type of each column. Results with a time zone,
    interval, JSON, XML, vector or object values are refused: choose the table instead.

File drop uses Tauri's drag-and-drop event, not HTML5 drop.

### Backup and restore (`Backup`)

**Partial**: not tried in the native window.

- **Back up now** (**Done**): database, contents (schema and data, schema only, data only),
  folder (`Documents/Teiú Studio/backups`), compression and password encryption.
  - The `pg_dump` and `pg_restore` installed by the user do the work, in the custom format. They
    must be of the server's major version or newer; the closest one is used.
  - They are searched in `PATH` and the usual install folders, since an app opened from the
    Finder gets a minimal `PATH`. `TEIU_PG_BIN` names another folder.
  - An encrypted backup is an [age](https://age-encryption.org) file (`.dump.age`), so the
    `age` tool can also open it. The password is not kept.
- **Schedule** (**Done**), one for each connection: **off**, daily or weekly, of one database;
  keep the last **7**, 30 or all.
  - It is off until the user turns it on. It runs at 02:00 local time, the first time at the
    next 02:00, then a day or a week after the last run.
  - It runs only while Teiú Studio and the computer are on. A missed backup runs once, when
    the app is next open.
  - It uses the password in the system password store and backs up schema and data. It is not
    encrypted, since no backup password is kept. The connection does not have to be open.
  - Every backup is verified, and a failed one is listed.
  - Through an SSH tunnel it signs in with the stored secrets or the agent. An SSH host key
    that is not already trusted fails the backup: nothing is trusted unattended.
  - Retention runs after a scheduled backup that did not fail. It removes only older
    backups of the same database made by the schedule, keeping the newest that did not fail
    the check. Manual backups, other files and files changed since are never removed.
- **Backups** (**Done**): when, database, type, size and check. Each backup is read back with
  `pg_restore` (verified, not verified or failed); a failed backup is listed without a file.
  The list shows the backups of the current connection.
- **Restore** (**Done**), from the list or **Restore from file…**: into a new database (default,
  `[name]_restored`) or replacing an existing one, in one transaction.
  - It needs a session that can write. Replacing is confirmed, in production by typing the
    connection name.
  - A new database is restored without owners and permissions, and is removed if the restore
    fails.
  - Replacing drops what the backup holds and creates it again. Objects created after the
    backup are kept, and if one of them depends on a replaced object, nothing changes. A
    data-only backup adds its rows.
- After a confirmed destructive statement, the result offers **Open backups**, also when the
  statement returns rows.

#### SQL dump (`DumpSql`)

**Partial**: PostgreSQL only; not tried in the native window. The **SQL dump** and **Full
backups** tabs are shown for PostgreSQL connections only, and the screen opens on the SQL dump:
MySQL's full backups are SQL already.

- **Tables** of the database in use, of every schema but PostgreSQL's own, each with
  **Structure** and **Data** boxes and the planner's row estimate (— when never analyzed).
  **Select all** checks every box. Tables of extensions are not listed.
- **Options:** method (**Custom** or **Quick**: every table with structure and data, without
  the other options); data as `INSERT`, `INSERT` with column names or `COPY`; 100, 1 or 1000
  rows per `INSERT`; **DROP … IF EXISTS** (checked); **CREATE DATABASE**; owners and
  permissions; gzip; file name.
- **Preview:** the start of the script of the first selected table, read from the server. It
  may show rows.
- **Export dump** asks where to save, then runs `pg_dump` (installed or downloaded) and writes
  the file, which only the user can read and which is not encrypted. The progress has
  **Cancel**. A failed or cancelled export leaves no file and does not touch an existing one.
- With the structure of every table selected, the whole database is dumped, with its views,
  functions and types. Otherwise only the selected tables are, with their schemas: what they
  depend on is not in the file, and the screen says so.
- Rows of a table whose structure is not selected take one `pg_dump` run for each section of
  the script, all on the same snapshot.
- **CREATE DATABASE** is written by the app, followed by `\connect`: `pg_dump --create` with
  `--clean` would drop the database.
- The app does not restore these files; run them with `psql`. Schedules make full backups only.

Differences from the design: several schemas are listed together, with `schema.table` names;
the file is saved through a save dialog, which starts in the backups folder; the preview is
real; the screen says that the file is not encrypted and what a partial dump leaves out.

#### Downloading the tools

When the computer has no `pg_dump` and `pg_restore`, or `mysqldump` and `mysql`, that work
with the server, one notice, on the **SQL dump** and on **Full backups**, says so and offers to
download them, showing version, size and origin, with progress and **Cancel**. Until they are
there, the SQL dump has no preview and cannot be exported. The design has no screen for this.

- An installed tool that works is always used before a downloaded one.
- Nothing is downloaded until **Download** is pressed.
- Versions are pinned, fetched over HTTPS from fixed origins, and checked against a SHA-256
  built into the app before anything is unpacked: PostgreSQL 14 to 19 from
  [theseus-rs/postgresql-binaries](https://github.com/theseus-rs/postgresql-binaries), a third
  party; MySQL 8.4 and 9.7 from Oracle's `cdn.mysql.com` (GPL, so never part of the installers).
- They are kept in the app's local data folder, listed under **Downloaded tools** in
  **Settings › Backups** with their size, and removed with **Remove**.
- Not offered: MySQL 8.4 for Intel Macs (Oracle publishes 9.7 only), MySQL on Windows ARM64,
  PostgreSQL 14 and 15 on Windows ARM64, MongoDB's tools, and MySQL newer than 9.
- The macOS builds need macOS 14 (MySQL) or 15 (PostgreSQL); the Linux ones need system
  libraries that may be missing on an old distribution.

#### MySQL

The screen, the schedule, the retention, encryption and the confirmations are those above. The
differences:

- The installed `mysqldump` and `mysql` do the work, of the server's major version or newer.
  `TEIU_MYSQL_BIN` names another folder. MariaDB's tools are not used, and a `mysql` client that
  cannot turn its `system` command off does not restore.
- A backup is plain SQL (`.sql`, `.sql.gz` when compressed, `.age` added when encrypted), with
  routines, events and triggers, and no database name. Only InnoDB tables are copied as they
  were at one moment.
- The password goes to the tools in an option file only the user can read, removed as soon as
  the tool has signed in. The user's own option and login files are not read.
- **Check:** the file is read back to the end and must have the first and last lines of a
  `mysqldump` file. The list says **complete**, not verified: no restore was tried.
- **Restore** reads the whole file before changing anything. It refuses a statement that names
  another database that exists on the server (a view or a foreign key may), switches, creates
  or drops one, sets something for the whole server, or is not of the kinds a dump holds. This
  guards against mistakes, not against a hostile file, whose statements run with the user's
  rights: restore only files you trust. A backup of a database whose routines or triggers name
  their own database can only replace that database.
- The `mysql` client runs in binary mode with its own commands off, so a file cannot run
  programs on the computer.
- Replacing is **not** in one transaction: MySQL cannot undo a change to a table, so a failed
  restore may leave the database partly restored. A file of rows alone is restored in one
  transaction.
- Views, triggers and routines keep their definers, which the user must be allowed to set.
- **Verify identity** trusts the system's certificates, and is refused through an SSH tunnel.

#### SQL Server

SQL Server writes its backups itself, on its own disk, so nothing is installed and no file
reaches this computer. The screen says so. The design has no screen for this: it is the one
above with these differences.

- **Back up now** runs `BACKUP DATABASE` with `COPY_ONLY` (the server's own differential backups
  are not affected) and `CHECKSUM`, into the server's default backup folder, as a `.bak` file.
  The list shows its path there. Only schema and data together; there is no folder to choose.
  Compression is used unless unticked, except on Express, which cannot.
- No password encrypts the file, and Teiú Studio cannot copy, download or delete it. So a
  schedule keeps every backup, and the files are removed on the server.
- **Check:** `RESTORE VERIFYONLY` with `CHECKSUM`: **verified** means that the server read the
  file back, not that it was restored. A user without `CREATE DATABASE` gets **not verified**.
- **Restore** works from the list, or from **Restore from a server file…** by its path on the
  server. The file must hold exactly one full database backup, and is verified first.
  - A new database gets data and log files of its own in the server's default folders, and is
    removed if the restore fails or is cancelled.
  - **Replacing** replaces the whole database, also what was created after the backup. The
    backup is restored under a temporary name, and only then are the two swapped and the old one
    dropped, so a failed or cancelled restore leaves the database as it was. It needs disk space
    for both, closes the open sessions, and the database is then owned by the restoring login.
    System databases are refused. It is confirmed, in production by typing the connection name.
- A cancelled backup is not listed; the server may keep part of its file. The database of a
  restore cancelled part-way is dropped, but the server may keep its data files.
- The user needs the server's permissions to back up and restore (`db_backupoperator` or more,
  and `dbcreator` to restore). Azure SQL Database, Synapse and Managed Instance are refused:
  they make their own backups.
- Tested against Azure SQL Edge, not SQL Server 2022 or a Windows server.

#### Oracle

**Not offered**: the rail's button is disabled and says why. Data Pump (`expdp`, `impdp`) and
RMAN run on the database server and write to its disks, which a desktop client cannot reach,
and a script assembled by the app (DDL and rows) would not be a backup that can be trusted to
restore. Ask the database administrator for a Data Pump or RMAN backup. **Export** saves the
rows of a table as CSV or JSON, which is not a backup.

### Command search (`Search`)

**Done.** `⌘/Ctrl K` or the field in the top bar opens one search over connections, tables,
saved queries and commands, with up to nine results. Arrows choose, Enter opens, Esc closes.

- Typed text is matched against the name and the kind of each result.
- Tables are those of the current connection's database, once it is connected. Views are not
  listed.
- A command is offered only when its screen exists.
- It does not open over a dialog or a waiting overlay.

## NoSQL screens

`Keys` and `Documents` are **Partial**; `Cassandra` is in part done (see [Cassandra](#cassandra));
the others are **Planned**.

| Screen | Contents |
|---|---|
| `Documents` (MongoDB) | JSON filter, sort and projection, **Find**, **Add document**, views as tree, JSON, table or structure, **Edit** per document. |
| `Keys` (Redis) | Key pattern, list of keys with type, value with expiry, **Change expiry**, **Edit value** and **Delete** with confirmation. |
| `Cassandra` | CQL editor with **Run**, partition and clustering keys of the table, result grid. The other screens are the ones above, as [Cassandra](#cassandra) describes. |

### MongoDB

**Partial**: not tried in the native window. The design has a placeholder for the documents screen
only; the other screens are the ones designed for PostgreSQL, adapted as below.

- **Connection:** either the fields or a connection string (`mongodb://` or `mongodb+srv://`).
  The string is a secret: it is kept whole in the system password store, never in the profile
  file or sent back to the interface, and only its hosts are saved, to show in the list. It
  says the hosts, user, TLS and replica set itself. Without a replica set name, the app talks
  to the one host given.
- **TLS** always checks the certificate and host name, against Mozilla's list of public
  authorities, not the system's store. A certificate of a private authority is refused.
- **SSH tunnel:** the driver goes through a SOCKS5 port on 127.0.0.1, open for the life of the
  session and protected by a random password, so TLS names the database server and replica set
  members are reached through the tunnel.
- **Tree:** Databases, each with Collections, Views and Indexes (as `collection.index`), and
  Users. System collections are not listed. Picking a collection or view opens its documents.
- **Documents:** filter, sort and projection are documents in MongoDB's extended JSON; 50
  documents a page, in the server's order unless sorted, with the number that match. Views
  **Tree**, **JSON**, **Table** and **Structure**. **Edit**, a double click and **Add
  document** edit a document in its card, as **Fields** (name, type and value of each, types
  without a control kept as they are) or as **JSON** text. **Command to run** shows what saving
  does: the whole document is replaced (the design shows an `updateOne` of the changed fields).
  **Cmd/Ctrl+Enter** saves, **Esc** cancels, leaving a changed document for another asks first,
  and the edit is kept while another screen is open. **Delete**, on each card, shows the command
  and asks, with the connection name in production. A write is
  refused if the document changed since it was found. A document that its text would not give
  back exactly, or longer than 100,000 characters, cannot be edited, nor one shown with a
  projection, which is only part of it. A projection cannot use the operators a filter cannot.
- **History and saved queries:** each **Find** and **Explain** is recorded, and **Save query**
  (also `⌘/Ctrl S`) keeps the find, as text: a line `find database.collection`, then `filter`,
  `sort` and `projection` lines. Turning pages and opening a collection are not recorded.
  **Open**, from History or Saved queries, fills the documents screen and runs nothing until
  **Find**. In a find that mentions a password, secret, token, key or credential, the string
  values are stored as `<redacted>`, and such a find is not saved.
- **Structure** (in place of the table screens): the fields of a sample of up to 1,000
  documents, in dot notation, with their types and the share of the sample that has them (at
  most 500 fields), and the indexes with keys, uniqueness and other options. **Create index**
  takes the key document and **unique**; **Drop** asks first, in production with the connection
  name. `_id_` cannot be dropped. Both need a connection that can write.
- **Query planner:** **Explain** explains the find that is shown with
  `explain("executionStats")`, which runs it and writes nothing. It shows the stages as steps,
  with the time of each where the server measured any, and the keys and documents examined. A
  scan of the whole collection suggests index keys from the filter and the sort, to be created
  in Structure.
- **Profiler:** of one database, chosen on the screen. The level (**Off**, **Slow operations**
  by the server's own threshold, **All operations**) is set only on a writable connection,
  after a confirmation, stays on the server after the app closes, and applies to every client.
  The figures are of the newest 10,000 operations still in `system.profile`, which is capped,
  grouped by query shape; the app's own operations are among them, except reading the
  profile. **Explain** appears on finds. It needs the privileges to read `system.profile` and
  to run `profile`. It does not work through `mongos`.
- **Export:** a collection, or the find that is shown, whole, as JSON (an array of extended
  JSON documents) or CSV. CSV has the top-level fields as columns: text as it is, unless it
  would read as JSON, and every other value as extended JSON; an absent field is empty.
- **Import:** JSON (an array, or one document after another as `mongoexport` writes) or CSV,
  into an existing collection. It only adds documents, and a repeated `_id` fails. In CSV an
  empty field leaves the field out and a value that reads as JSON is taken as such. The whole
  file is read before anything is written. With a replica set or sharded cluster it is one
  transaction, subject to the server's transaction limits; **without one a failure or Cancel
  leaves the documents already added**, and the screen says so. Read-only connections cannot
  import; production needs **Enable writing**.
- **Backup and restore:** with the `mongodump` and `mongorestore` of the MongoDB Database
  Tools, found in `PATH` and the usual folders, or in `TEIU_MONGO_BIN`. One database, its
  documents and indexes (no schema-only or data-only, no users), as an archive (`.archive`,
  `.archive.gz`, `.age` added when encrypted). The password or connection string is given in a
  configuration file only the user can read, never in the arguments, and is removed once the
  tool has it. Writes made during a backup may be in it only in part. **Check:** the file is
  read to its end (**complete**). Restore reads the whole file first, takes one that holds one
  database, restores only into the chosen database, and stops at the first error. A new
  database is dropped again if it fails. **Replacing** drops each collection of the backup and
  restores it, keeping the others; a failure leaves the database partly restored. `admin`,
  `config` and `local` are not backed up or restored. TLS is checked by the tool against the
  system's authorities. Through an SSH tunnel it works only for one host without TLS given in
  the fields. Schedules work as for the other engines.
- **Not there:** aggregation, collection management, the ER diagram, the formatter, and
  cancelling a find or an explain (the query timeout ends it, 60 seconds when the timeout is
  off).

### Keys (Redis)

**Done**, with the limits below. It takes the place of the SQL workspace for a Redis
connection. Its [console](#redis-console) is opened by **New query** (Cmd/Ctrl+T, or the
command search), and the **SQL workspace** button of the rail goes back to the keys. Saved queries, History, Profiler and Import and export work; the other tools of
the rail need SQL or tables and are disabled. What the keys screen does is not recorded in the
history.

- The tree lists the databases (`db0`…), in each the folders of keys that share what comes
  before the first `:`, and the ACL users. It reads about 10,000 keys of a database to find the
  folders and shows 500 keys of each, saying when there are more.
- The list is read with `SCAN`, a page of about 100 keys at a time (**Load more**); `KEYS` is
  never sent. The pattern is Redis's own `MATCH` glob, applied on Enter.
- Strings, hashes, lists, sets and sorted sets (highest score first) are shown. Other types,
  such as streams, show only their name and expiry and can be deleted.
- At most 1,000 elements and 1 MiB of a value are read. A cut value, or one that is not UTF-8
  text (shown escaped, as `\xNN`), cannot be edited.
- **Edit value**, or a double click on the value, edits it where it is shown: a string as text,
  with **Format** for JSON, and the others as rows. **Commands to run** lists what saving sends.
  **Cmd/Ctrl+Enter** saves and **Esc** cancels; leaving a changed value asks first, and the edit
  is kept while another screen is open. It writes only what changed, keeps the expiry, and is refused if the key changed since
  it was read. An edit that drops elements asks first. It cannot rename a key or change its
  type.
- **Add field**, **Add item** or **Add member**, under the value shown, opens the editor on a
  new element.
- **New key** takes a name, a type, an expiry in seconds or none, and the value or its
  elements, and shows the commands. A name that exists is refused and left as it is.
- **Auto refresh** (a switch, off at first, with an interval of 1, 5, 10 or 30 seconds) and **Refresh now** read the list,
  as far as it was loaded, and the key shown again. It waits while a value is edited, a dialog
  is open or the window is hidden. The line under it says when the list was last read.
- The list is resized by dragging the handle beside it, or with the arrow keys on it; a double
  click puts it back. The width and the refresh interval are remembered.
- **Change expiry** (not designed either) sets a number of seconds or removes the expiry.
- **Delete** asks first. In production, it and an edit that drops elements also need the
  connection name typed.

### Redis console

**Done.** The SQL workspace's editor and results, for Redis commands: one command per line,
quoted as `redis-cli` quotes (`"a b"`, `"\x00"`, `'it\'s'`), with `#` comments. **Run** sends the
selection or the whole tab. Every line is checked against the [allow-list](#safety) before the
first is sent; a command the server refuses stops the script at its line, and what ran before
stays. It is not a transaction. The grid shows the reply of the last command, at most the row
limit of Settings. **Cancel** stops waiting and sends nothing more, but cannot stop a command
already sent. There is no completion, formatter or planner, and the query timeout of Settings
does not apply: a command has 30 seconds.

Scripts are recorded in the history and can be saved, as SQL is. A line that is not understood
or not allowed is hidden whole there, except that `AUTH`, `HELLO`, `ACL`, `CONFIG` and
`MIGRATE` keep their name. An allowed line that mentions a password, token or secret keeps its
command and first argument only. A secret in a line that names none of those words is not
recognized. A script that loses anything this way cannot be saved.

### Redis profiler

**Done.** The Profiler screen shows the server's slow log (`SLOWLOG GET`, the 128 newest
entries of each node), the slowest first, with the threshold the server logs from, and takes a
command to the console. It is read on opening and on **Refresh**; there are no per-minute
figures or recording. Arguments of commands that take or mention a password are hidden. The
app never changes the threshold or clears the log.

### Redis keys in files

**Done.** Import and export works with keys instead of tables. **Export** writes every key that
matches the pattern to a JSON file, whole values and remaining expiry included: strings,
hashes, lists, sets and sorted sets. Streams and other types are left out and counted. It is
not a snapshot: keys that change while it runs are written as they are when read.

**Import** reads such a file, checks all of it before writing anything, and writes one key at a
time, each in a transaction with its expiry, which counts again from the import. If keys of
the file exist already, it asks before replacing them (with the connection name in production),
and replaces only those that existed then. A failure or Cancel leaves the keys already
written. It is refused on a read-only connection and on production until writing is enabled.

### Redis Sentinel and Cluster

**Done**, with the limits below. The same allow-list, read-only default and confirmations
apply.

- **Sentinel:** the host and port (26379) are a Sentinel's, or several separated by commas,
  and the master is found by its name. Sentinels are asked without signing in, and with the
  connection's user and password only if they demand it; a Sentinel with a password of its own
  is not supported. The server it names must say it is the master. After a failover,
  reconnect: the app does not follow it while connected.
- **Cluster:** give any node, or several. The app keeps a connection to each master and sends
  each command to the one that holds its first key; keys of different slots in one command are
  refused by the server. Only database 0. The keys screen, export and slow log cover every
  master; a console command without a key (`DBSIZE`, `SCAN`, `INFO`) asks one node only.
  When a key has moved, the command fails and the next one reads the slots again. A slot being
  migrated (`ASK`) is not followed. Replicas are not read.
- With **TLS**, each certificate must name the address Sentinel or the cluster announces.
- With an **SSH tunnel**, every connection goes through it, with no local port. All the
  announced addresses, not only the one typed, must be reachable from the SSH server; a
  cluster that announces addresses only clients outside it can reach does not work.

## Settings

Screen `Settings`. **Done**: it opens from the rail and with `⌘/Ctrl ,`. Themes, Language,
Shortcuts, Editor, Connections and safety, Updates and About are done. Backups has the defaults for new backups, and verification is locked on. About lists only PostgreSQL, the engine that works. Defaults in bold.

| Section | Setting | Values |
|---|---|---|
| Themes | theme | the fifteen above, grouped as Standard and High contrast, **Teiu** |
| Language | language | **English**, Português, Español, 简体中文, 日本語, Deutsch, Italiano, Français, 한국어, Nederlands, עברית, Русский |
| Editor | font family | **Fira Code**, JetBrains Mono, Source Code Pro, IBM Plex Mono, an installed font, a typed name |
| | font size | 10 to 24 px, **13** |
| | line height | compact, **normal**, relaxed (1.4, 1.7, 2) |
| | weight | **regular**, medium, bold, extra bold |
| | ligatures | **on** |
| | also use in result grids | **on** |
| | indent using | **spaces**, tabs |
| | indent width | **2**, 4, 8 |
| | autocomplete | **on** |
| | uppercase keywords when formatting | **on** |
| | wrap long lines | **off** |
| Connections and safety | confirm risky statements | **on**, locked |
| | production opens read-only | **on**, locked |
| | review table edits before saving | **on**, locked |
| | query timeout | 10 s, **30 s**, 5 min, off |
| | disconnect when idle | 10 min, **30 min**, never |
| Backups | folder | `Documents/Teiú Studio/backups` |
| | schedule | set for each connection on the backup screen, **off** |
| | backups to keep (new schedules) | **7**, 30, all |
| | compress | **on** |
| | verify | **on**, locked |
| | encrypt with a password | **off** |
| Updates | check for updates automatically | **on** |
| | download in the background | **off** |
| Shortcuts | read-only list | see below |
| About | version, platforms, databases | |

- **Query timeout** is a `statement_timeout` on the editor's server session, for Run and
  Explain. Export, import and the table editor use sessions of their own and are not limited
  by it. A new value waits until no transaction is open. **Off** leaves the server's own
  limit, and a script can change it.
- **Disconnect when idle** closes a connection not used for that long: no input while it is
  active and nothing running. It never closes one with an open transaction, an operation
  running or waiting for confirmation, or unsaved table edits, nor during an export or
  import. Results stay. Temporary tables and session settings are lost with the session.

### Updates

**Done**, tried on macOS with a local server (`dev/try-update.sh`), not yet from a published
release. The first version that has it, 0.6.0, must be installed by hand.

- The app reads `latest.json` from the newest full release on GitHub: at launch and once a
  day while **Check for updates automatically** is on, and when **Check now** is pressed. It
  is the only thing a check sends or reads. A failed automatic check says nothing; a failed
  manual one shows why.
- A button at the far right of the top bar, and on the home screen, appears only when there
  is something to say: **Update available**, **Downloading update**, **Restart to update**,
  **Installs on quit**, **Update failed**.
- **Available** shows both versions, the size and the release notes, with **Skip this
  version**, **Later** and **Download and install**. A skipped version is offered again only
  by **Check now**; a later one is offered as usual.
- **Downloading** shows the progress; **Hide** keeps it going and **Cancel download** stops
  it. **Download in the background** starts it without asking and never installs.
- **Ready** warns of a running query or operation and of uncommitted or unsaved changes, with
  **Install when I quit** and **Restart now**. Nothing installs or restarts otherwise. The
  servers are asked about open transactions; one that is busy or does not answer in 2 seconds
  counts as having one. Forms being filled in count as unsaved.
- An installation that fails is not tried again on quit.
- The package is verified against the key built into the app before it is installed, and its
  signature has to name the version that was offered.
- The text of the editor tabs is written to the app's data folder for the restart, and read
  and removed at the next start. It is encrypted, with a key in the system's password store
  that is removed with it. While an update waits for the quit, it is written again when typing
  pauses. Without a password store, updating in place is not possible.
- **Settings › Updates** has the installed version, the last check, **Check now**, the same
  states inline and the two switches. Its **Restart now** opens the dialog with the warnings.
- A copy built from source or packaged by a distribution says it cannot update itself.
- Windows runs the installer passively with `/UPDATE`: folder, scope, file association,
  context menu and shortcuts stay as chosen. An installation for everyone asks for
  administrator approval.
- `.deb` and `.rpm` are installed with `pkexec`; closing its prompt installs nothing. The
  verified package is handed to it directly and kept in a folder only root can open.

## AI access (MCP)

Screens `Mcp` and `McpApproval`. **Partial.** The server, the permissions, the approval bridge,
the activity log and the tools below work, and so do the `Mcp` screen and the approval
dialog (`McpApproval`).

Teiú Studio runs an MCP server that assistants start with:

```json
"teiu": { "command": "teiu-studio", "args": ["mcp"], "env": { "TEIU_MCP_TOKEN": "…" } }
```

Each assistant has a token of its own, generated by the app and shown once, in the copied
configuration; only its hash is kept. Besides the tools below, `list_connections` tells an
assistant which connections it was given: name, engine, environment and tools, never how to
reach them.

The server is off and every database is denied by default. Permissions are per assistant and
per database; each tool is **Off**, Ask or Allow.

| Group | Tools |
|---|---|
| Explore | `describe_schema`, `sample_rows`, `er_diagram` |
| Query | `run_read`, `run_write`*, `saved_queries`, `save_query`, `history` |
| Performance | `explain`, `profile` |
| Move data | `export`, `import`* |
| Backup and restore | `list_backups`, `backup`, `restore`* |

\* Changes data: **Allow** runs it without asking. On production it is **Off** until the user
types the connection's name, and a connection moved to production does not keep what it had.
Read-only connections take no writes.

A tool that an engine cannot do, or that a connection does not allow, is not listed for it:

| Tool | PostgreSQL | MySQL | SQL Server | Oracle | MongoDB | Redis | Cassandra |
|---|---|---|---|---|---|---|---|
| `er_diagram` | yes | yes | yes | yes | no | no | yes |
| `explain` | yes | yes | yes | yes | yes | no | yes |
| `profile` | yes | yes | yes | yes | yes | slow log | no |
| `list_backups`, `backup` | yes | yes | yes | no | yes | no | no |
| `restore` | yes | yes | no | no | yes | no | no |

The other tools exist on every engine. SQL Server's backups are files on the server, which
cannot be kept from changing after an approval, so an assistant does not restore them.

What each tool that writes or reads files does:

- `run_write` runs one SQL or CQL statement, one Redis command, or inserts, replaces or deletes
  one MongoDB document. Only a plain `INSERT … VALUES`, an `UPDATE … WHERE` that calls only
  built-in functions, and their equivalents count as removing nothing. Everything else is
  treated as `DELETE`, `DROP` or `TRUNCATE`, and is refused while these are blocked. It
  returns no rows.
- `export` and `import` take a bare file name in `mcp_files/<assistant>/<connection>` inside
  the app's data folder. An export never overwrites and keeps to the row limit. An import file
  has at most 20 MB, is read once, and what was read is what runs after the approval, which
  shows its size and SHA-256.
- `list_backups` shows this connection's backups. `backup` writes to the app's backup folder,
  unencrypted. `restore` takes a backup of that list, copies it before asking, and restores the
  copy into a new database or, unless blocked, over the one it was made of. Encrypted backups
  are restored in the app.
- `history` and `saved_queries` show only this connection's. `save_query` never replaces a
  query.

| Preset | Allows |
|---|---|
| None | nothing |
| Schema | `describe_schema`, `er_diagram` |
| Read | Schema, plus `sample_rows`, `run_read`, `saved_queries`, `explain`, `list_backups` |
| Write | Read, plus `run_write` and `save_query` as Ask |

Limits per assistant and database (default first): `DELETE`, `DROP` and `TRUNCATE` blocked,
ask or allow; 100, 500, 1000 or unlimited rows per result; timeout of 30, 10, 60 s or unlimited. An answer is cut
at 1 MiB whatever the row limit, and Redis keeps its own 30 s for a reply. Hidden columns (for example
`*.password_hash`) are never sent, exports included.

With hidden columns the app runs the query and filters the result, and refuses, before
running, a query that names one anywhere. On a table that has one, only plain columns and `*`
can be read, with joins, conditions, grouping and ordering; whole rows, aliases, expressions,
subqueries and set operations are refused. Composite and object columns are left out whole,
and the server's error messages are not passed on. **Not covered:** views and functions in the
database that expose the data under another name, copies of it in other tables or keys, and
text that holds it without naming the column. The screen must say so.

The other tools keep to this. `explain`, `backup` and `restore` are not available while columns
are hidden. `run_write` accepts only written-out values into named columns, with conditions
like those of a read; in MongoDB only inserts. An import runs no script, and Redis accepts no
command that rewrites part of a string. `history`, `saved_queries` and `profile` show no value:
a single read is shown with its strings and numbers masked, and other statements by their
first word.

The screen has the server's switch, the assistants, the databases (every saved connection,
each with its own switch; a denied one can still be set up), the presets, the **Tools** and
**Limits** of the chosen assistant and database, **Revoke on all databases**, **Delete
assistant** and the activity log, read again every few seconds. **Add assistant** asks only for
a name, then shows the configuration with its token, once, with **Copy config**. **Copy config**
on the screen makes a new token for the chosen assistant, after a confirmation, since the one in
use cannot be shown again.

A request that must be asked is denied when the app is not running, its window is closed or
minimized, or the dialog is not listening. It runs only exactly as shown.

A request that must be asked, a read included, opens a dialog **(Done)** whose title says what
is wanted, with the connection, database, environment, the number of rows when known and the
request, with **Deny** and **Allow once**. No answer in 60 seconds means deny, and so does
`Escape`; `Enter` presses nothing. The request is shown whole, in the order it is written, with
control, bidirectional and other invisible characters written as their code points. Requests
are shown one at a time, the oldest first, and **Allow once** is off for the first second of
each, so a click meant for something else approves nothing. A tool set to **Ask** is asked
about every time, and so is a statement that may remove data unless the limit is **Allow**.
With both on **Allow** nothing is asked: an assistant can then delete or drop without
confirmation, including when text it read in the database led it to.
On production, choosing **Allow**, or the first tool that writes, takes typing the
connection's name. An activity log keeps time,
assistant, database, request and result. **Revoke on all databases** removes an assistant's
access. Passwords and connection settings are never exposed.

`run_read` runs on a read-only session in PostgreSQL, MySQL and Oracle 23 or later. SQL
Server, MongoDB, Redis, Cassandra and older Oracle have none: the app's lists of what only
reads apply, and the screen recommends a database user that cannot write. SQL and CQL reads
must also be one `SELECT` without comments that calls only listed built-in functions.

## Windows installer

**Partial**: compiled with `makensis`, never run on Windows. Screens `InstallWelcome`,
`InstallScope`, `InstallFolder`, `InstallOptions`, `InstallProgress`, `InstallFinish`,
`ContextMenu` and `Uninstall`.

- English, Portuguese (Brazil), Spanish and Simplified Chinese, with the sidebar, header and
  icon of the app.
- **Who to install for**: **Only for me** (`%LOCALAPPDATA%\Teiú Studio`), selected unless a
  previous install was for everyone, or everyone (Program Files). **For everyone** is disabled
  without an administrator account.
- **Options**, all checked at first: open `.sql` files with Teiú Studio, the right-click entry,
  a desktop shortcut and the Start menu. An unchecked one registers nothing. The choices are
  remembered for the next version. A silent or passive install with no earlier choice does not
  take the default of `.sql`.
- Only keys of Teiú Studio are written: its file type, its entry in **Open with** and its verb
  under `SystemFileAssociations\.sql`, which shows whichever app is the default. The default of
  `.sql` is taken only with the first option, and given back on uninstall unless another app
  took it since.
- **Uninstall** has **Also delete app data**, unchecked. It runs `teiu-studio purge-app-data`,
  which removes the stored passwords and the app's two folders (`studio.teiu.app` in
  `%APPDATA%` and `%LOCALAPPDATA%`). Links are removed, never followed. Backups, `.sql` files
  and the chosen backup folder are kept. An update deletes nothing.

Where it differs from the design:

- The language is picked in a small window before the first page, not on the welcome page:
  NSIS loads its texts before the window opens.
- Pages, fonts and buttons are those of NSIS.
- With an administrator account Windows asks for confirmation when the installer and the
  uninstaller start, also for **Only for me**. No password is needed for it. Without one there
  is no prompt.
- **Cancel** is disabled while files are copied, so nothing is left half installed.
- The finish page names the Start menu and `.sql` files only when both were set up.
- **Delete app data** removes what the person running the uninstaller has: other users of an
  install for everyone keep theirs.

The template, `src-tauri/windows/installer.nsi`, is a copy of Tauri's with marked changes, to
be applied again after a Tauri upgrade. The release also builds an MSI, which has none of these
screens or options; whether to keep offering it is open.

## Shortcuts

| Action | Keys (`⌘` or `Ctrl`) | Status |
|---|---|---|
| Run query or selection | `Enter` | Done |
| Command search | `K` | Done |
| Explain query | `E` | Done |
| Save query | `S` | Done |
| Format query | `Shift F` | Done |
| New query tab | `T` | Done |
| Settings | `,` | Done |

### Editor font

**Done**. Screen `SettingsEditor`. A card with a live preview and **Restore defaults**, which
resets the font settings and leaves indentation alone.

- The four included families are bundled, so they work offline; their licenses (OFL) and
  Arimo's are installed with the app, from `src-tauri/licenses`.
- **Installed on this computer** lists the monospaced families the system reports. Any other
  font can be typed. A font that is not found shows a warning, and Fira Code is used.
- The choice applies wherever code is shown: the editor, including the Redis console, saved
  query previews, read-only code, the JSON editor and the diff reviews. The JSON editor keeps
  ligatures off, so that its two text layers stay aligned.
- **Extra bold** on a font without that weight (all but JetBrains Mono and Source Code Pro) adds
  a thin outline, as the prototype does.
- **Also use in result grids** changes only the family of the result grids and data tables. With
  a font that is not bundled, natural column widths follow the width of its `0`, so a
  proportional font may cut some values short until the column is resized.
- Preferences saved before are kept: the font size, and the tab width as the indent width.

Differences from the design: the help of **Indent using** also says how to leave the editor with
the keyboard; the preview moves under the controls in narrow windows; only the groups of fonts
found on the computer are listed; and Tab in the JSON editor still moves the focus.

## Storage and security

**Done** for what exists.

- Connections are a JSON file in the app's data folder, without passwords.
- Passwords, connection strings, SSH passwords and SSH key passphrases live only in the macOS Keychain, Windows Credential Manager or the Linux keyring.
  On macOS they are all in one Keychain item (service `studio.teiu.app`, account `vault`), so
  the system asks for its password once per installed version; the items of earlier versions
  move into it when first read.
  They are never written to files, logs or error messages, and never sent back to the
  interface.
- Only the Rust side talks to databases; the interface calls it through `src/ipc`.
- The content security policy allows no remote code.
- Besides the databases, their SSH servers and the backup tools you ask it to download, the
  app connects to GitHub to look for updates. The check can be turned off.
- AI access: `mcp.json` holds the permissions and the hash of each assistant's token;
  `mcp_activity.jsonl` holds what was asked, without results. The running app is reached over a
  Unix socket or a Windows named pipe that only the same user can open, never a network port.
  A program that runs as the same user can change these files: the permissions bound what is
  asked through MCP, not what such a program can do.

See [docs/architecture.md](docs/architecture.md).

## Delivery phases

1. **PostgreSQL vertical slice**: connections, object browser, editor, results, safety.
   Done.
2. **Remaining screens** with PostgreSQL.
3. **More engines**: MySQL first, then the others.
4. **AI access** over MCP.

Controls for later phases stay disabled until they work. Progress is in [TASKS.md](TASKS.md).

## Open questions

To decide before building the screen concerned:

1. **Row limit:** decided. The design adds `LIMIT 100` to queries without one and offers a row
   limit; the app does neither. Queries run as written and every row is brought.
2. **Backup engine:** decided: the `pg_dump` and `pg_restore` installed by the user.
3. **Schedule:** decided: a fixed 02:00 while Teiú Studio is open, a missed backup runs when
   it is next open, and it is off until turned on (the design shows daily).
4. **Command search results** for engines without tables.
5. **Missing forms:** new document and add assistant are only placeholders in the prototype.
   Edit value and expiry were too; see [Keys](#keys-redis) for what was built.
6. **Fonts:** the design system asks to confirm the official wordmark font.
