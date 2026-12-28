# Tasks

Progress of Teiú Studio. `[x]` done, `[ ]` to do.

## Phase 1 — PostgreSQL vertical slice

- [x] Tauri 2 + React + Rust project, themes and translations from the design system
- [x] Saved connections, passwords in the system password store
- [x] Object browser and database selector
- [x] SQL editor with completion, run and cancel
- [x] Result grid limited to 1,000 rows
- [x] Confirmation of destructive statements, read-only production
- [x] Sample database and tests

## Project setup

- [x] CI workflow
- [ ] First green CI run on GitHub
- [x] Contributor and architecture docs, changelog, license
- [ ] Make `development` or `master` with the app the default branch on GitHub

## To verify

- [ ] In-app update from a real release on macOS, Windows (both scopes, `.exe` and `.msi`)
  and Linux (AppImage, `.deb`, `.rpm`)
- [x] The signing key, its two secrets and `plugins.updater.pubkey`
- [ ] `⌘K` / `Ctrl K` and focus in the native window
- [ ] The home screen in the native window
- [ ] The export save dialog, and exporting and cancelling from the native window
- [ ] The import file dialog, file drop, and cancelling from the native window
- [ ] Backup and restore in the native window: folder and file dialogs, and finding the client
  tools when the app is opened from the Finder
- [ ] SQL dump in the native window: the save dialog, the preview and cancelling
- [ ] Downloaded tools actually running: no downloaded binary has been run yet, on any platform
- [ ] Download, progress, cancel and remove in the native window, also on Windows and Linux
- [ ] MySQL backup and restore with client tools installed on the computer (macOS, Windows,
  Linux): the tests use those of the sample database's container
- [ ] MySQL backup with `Verify identity` against a certificate the system trusts
- [ ] SQL Server backup and restore against SQL Server 2022 and on Windows (the tests use Azure
  SQL Edge), with a login that is not `sysadmin`, and in the native window
- [ ] A scheduled backup firing in the native window, with the password read from the system
  store while the app is in the background
- [ ] Native window on macOS, including the position of the window buttons
- [ ] TLS connections (`Require` and `Verify full`) against a server with TLS
- [ ] SSH tunnel on Windows and Linux, including the agent
- [ ] The key file dialog and SSH password storage in the native window
- [ ] The app running on Windows and Linux
- [ ] Renaming and deleting saved queries and folders in the native window
- [ ] Translated errors, window buttons and the duplicated connection's name in the native window
- [ ] The themed icon in the macOS dock, the Windows taskbar and Linux desktops

## Phase 2 — Remaining screens (PostgreSQL)

- [x] Saved queries
- [x] Rename and delete saved queries and folders
- [x] Query history
- [x] History records the planner, table Apply and Add column, not only Run (#75)
- [x] Table editor
- [x] Table structure
- [x] Query planner
- [x] Profiler
- [x] ER diagram
- [x] Export to CSV, JSON and SQL inserts
- [x] Import from CSV, JSON and SQL files
- [x] Backup and restore: manual, scheduled, retention and verification
- [x] Search (`⌘K` / `Ctrl K`)
- [x] Home screen (`WelcomeBack`)
- [x] Settings screen: themes, language, shortcuts and about
- [x] Editor preferences
- [x] Editor font and indentation (#200)
- [ ] Try the editor font in the native window on each system: installed and typed fonts (also
  ones installed by the user on macOS), bundled fonts offline, grid widths with other fonts, and
  the license files in the installers (#200)
- [x] App icon that follows the theme, and full-tile icon on Windows and Linux
- [x] Safety preferences: query timeout and idle disconnect; the guards are locked on
- [x] Backup preferences
- [x] Format query
- [x] Workspace gaps: column types in suggestions, connection hint, new tab shortcut
- [x] Table, view, schema and keyword types in suggestions (#81)
- [x] Object browser remembers open nodes and the last database of each connection
- [x] SSH tunnel for connections
- [x] Planner and profiler polish: elapsed time, empty Profile tab and chart description
- [x] Import lists only tables; **Open backups** after destructive statements that return rows
- [x] Translate the remaining labels and backend messages (#82)
- [x] PostgreSQL: object tabs, object menu with Drop and the object filter (#106)
- [ ] Object tabs and object menu on the other engines
- [x] Export SQL from a table's tab and its menu (#105)
- [ ] Export SQL of views, functions and the other objects
- [ ] Try the object tabs in the native window
- [x] PostgreSQL: SQL dump tab in Backup and restore (#105)
- [x] PostgreSQL: users, groups, table privileges, review and apply (#137, #138, #139, #140)
- [ ] Try the users and permissions screens in the native window, and as a role with
  `CREATEROLE` that is not a superuser
- [x] Users and permissions for MySQL, SQL Server and Oracle (#141)
- [ ] Try them in the native window, on SQL Server 2022 (only Azure SQL Edge was at hand), on
  Azure SQL Database, on Oracle 19, and with accounts that are not administrators
- [x] Download `pg_dump`/`pg_restore` and `mysqldump`/`mysql` when missing (#136)
- [x] No file open: close every tab, New query, Open file and recent files (#107)
- [x] Open `.sql` files from the system and by drag and drop (#92)
- [x] Highlight read-only SQL and JSON on every screen that shows code (#188)
- [ ] Try the highlighting in the native window, in each theme (#188)
- [ ] Try `.sql` files on the built installers: double-click and Open with on each system, the
  drop overlay in the native window, and the second launch on Windows and Linux (#92)
- [x] macOS disk image window (#101)
- [ ] Look at the disk image window in Finder, in light and dark mode, and at the one built by
  a release rehearsal (#101)
- [x] Linux first run system integration screen and its Settings section (#102)
- [ ] Try the system integration on Linux, with the AppImage, `.deb` and `.rpm` (#102)

## Windows installer

- [x] Branding and four languages, who to install for, options, finish page (#93 to #98)
- [x] Right-click entry for `.sql` files (#99)
- [x] Uninstaller that deletes app data and passwords when asked (#100)
- [ ] Try the installer on Windows 10 and 11: each page in each language, both scopes, each
  option on and off, upgrade over 0.4.0, uninstall with and without app data (#93 to #100)
- [ ] Decide whether the release keeps offering the MSI, which has none of this

## Phase 3 — More engines

- [x] Engine in the profile, one place that chooses the driver, per-engine form and dialect (#25)
- [x] MySQL: connection, object browser, editor, safety (#26)
- [x] MySQL: query planner (#121)
- [x] MySQL: profiler (#122)
- [x] MySQL: ER diagram (#117)
- [x] MySQL: table editor (#116)
- [x] MySQL: table structure and Add column (#115)
- [x] MySQL: SQL inserts in export (#118)
- [x] MySQL: import (#119)
- [x] MySQL: backup and restore (#123)
- [x] MySQL: formatter (#120)
- [x] SQL Server: connection, object browser, editor, history, CSV and JSON export, safety (#27)
- [x] SQL Server: table editor and table structure (#27)
- [x] SQL Server: ER diagram, SQL inserts in export and formatter (#27)
- [x] SQL Server: import of CSV, JSON and SQL files (#27)
- [x] SQL Server: backup and restore (#150)
- [x] SQL Server: query planner and profiler (#27)
- [x] SQL Server: catalog reads chosen as deadlock victim are sent again (#172)
- [x] SQL Server: Security folder and Agent job names in the tree (#186)
- [ ] SQL Server: try the jobs list against a server with an Agent, and the folder in the native
  window (#186)
- [ ] SQL Server: Windows and Microsoft Entra ID authentication (#27)
- [x] Oracle: connection, object browser, editor, history, CSV and JSON export, safety (#28)
- [x] Oracle: table editor, table structure, ER diagram, SQL inserts and formatter (#151)
- [x] Oracle: import of CSV, JSON and SQL files, query planner and profiler (#152)
- [x] Oracle: backup and restore left disabled, since Data Pump and RMAN run on the server (#152)
- [ ] Oracle: wallet password, cancel over TLS, `DBMS_OUTPUT`; test against 19c and a TLS server (#28)
- [x] MongoDB: connection, object browser, documents screen, safety (#29)
- [x] MongoDB: sort and projection, history, saved queries, import and export, structure and
  indexes, query planner, profiler, backup and restore (#153)
- [ ] MongoDB: private certificate authorities (#29)
- [ ] MongoDB: try the screens in the native window, and backup through an SSH tunnel (#153)
- [x] Redis: standalone connection, TLS, SSH tunnel, key tree, keys screen and safety (#30)
- [x] Redis: Sentinel and Cluster modes (#30, #155)
- [x] Redis: console with history and saved commands, slow log, export and import of keys (#155)
- [ ] Redis: follow a failover or an `ASK` redirection, export streams, try TLS against real servers
- [x] Cassandra: connection, tree, CQL editor with the table's keys, safety (#31)
- [x] Cassandra: table editor, structure, diagram, import, CQL inserts, formatter and query
  tracing (#154); no profiler or backup, which the server cannot support faithfully
- [ ] Cassandra: try TLS against a real server, and the screens in the native window (#31)

## Phase 4 — AI access

- [x] `teiu-studio mcp` over stdio, permissions per assistant and connection, tokens, limits,
  hidden columns, activity log and the approval bridge (#32)
- [x] `describe_schema` and `run_read` on every engine (#32)
- [x] AI access screen (#33)
- [x] Approval dialog (#34)
- [ ] Try the approval dialog in the native window on each system, with a real assistant
- [ ] Try the AI access screen in the native window: the server switch, **Copy config** and the
  configuration with a real assistant
- [x] Review the interface's padding, margins and gaps (#170)
- [ ] Check the spacing in the native window on each system (#170)
- [x] Select cells in the results grid and the table editor, and copy them (#178)
- [ ] Try cell selection and copy in the native window on each system, with the system's Copy
  menu and a paste into a spreadsheet (#178)
- [x] Resize columns in the results grid and the table editor's data (#185)
- [x] Every row in the table editor's data, drawing only the rows in view
- [ ] Try column resizing in the native window on each system (#185)
- [x] The other tools: `sample_rows`, `er_diagram`, `run_write`, `saved_queries`, `save_query`,
  `history`, `explain`, `profile`, `export`, `import`, `list_backups`, `backup`, `restore` (#32)
- [ ] Try `mcp` on Windows and Linux, and keychain access from it on each system
- [x] Review changes as a diff, with the SQL in its own tab (#109)
- [ ] Try the diff review in the native window, on each engine with the table editor (#109)
- [x] View and edit `json` and `jsonb` values in a tree or as text (#108)
- [ ] Try the JSON panel in the native window, on each engine with JSON columns (#108)

## Server versions (#194)

- [x] Read the version on connect, warn below the oldest supported one and disable what needs a
  newer server
- [ ] Confirm the oldest supported version of each engine
- [ ] Try SQL Server 2017 to 2025 and Oracle 19c, which did not run on the development computer
- [ ] Try the warning and the disabled features in the native window
- [ ] Decide on MariaDB

## Tests

- [x] Rewrite the existing tests to follow the testing rules in AGENTS.md

## Release

- [x] Install script for macOS and Linux (`install.sh`)
- [x] Landing page at teiu.studio (`site/`), published by the site workflow
- [x] `llms.txt` on the website, held to the page by a test (#238)
- [x] Release workflow on version tags, creating a draft GitHub release
- [x] x64 and ARM64 builds for macOS, Linux and Windows, built by the release workflow
- [ ] Cover the same targets in the CI build
- [x] Decide on code signing for macOS and Windows: 0.1.0 has no certificate (macOS ad-hoc)

## Ideas and debts

- [x] Backup and restore through an SSH tunnel, with a local forward for `pg_dump`
- [x] SSH tunnel: `ssh-agent`, password sign-in, host certificates and a file picker for the key
- [ ] SSH tunnel: keyboard-interactive sign-in and Pageant
- [x] Fix the findings of the update and safety review (#228)
- [ ] Try an update from a published release on Linux, with `pkexec`, and on Windows
- [x] Split the frontend bundle: screens, the editor and the mascot art load when first used
- [x] A skill for the MCP server, held to its tools by a test (#237)
- [ ] Try the skill with an assistant on the sample database: read, approval, denial, hidden columns
- [ ] Try the skill in Cursor
- [x] Keep the grids' scroll bar out from behind the sticky header
- [ ] Look at the grids' scroll bar in the native window, on macOS, Windows and Linux
- [x] AI access: unlimited rows per result and query timeout
- [x] macOS: keep every secret in one Keychain item
- [ ] Count the Keychain prompts on macOS after an update from a build with the single item
- [x] Redis: refuse a connection that did not sign in
- [x] Japanese, German, Italian, French, Korean, Dutch and Hebrew in the app, website and installer (#236)
- [ ] Have native speakers review the new translations
- [ ] Check the screens in each new language, and Hebrew right to left, in the native window
- [ ] Check the installer pages in each new language on Windows
- [x] Website: the command that installs the skill for AI agents (#242)
- [ ] Publish the website only once `skills/teiu-studio` is on `master`
- [x] Russian in the app, website and installer (#248)
- [ ] Have a native speaker review the Russian translation, and check its installer pages on Windows
