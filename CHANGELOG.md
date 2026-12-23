# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Desktop app for PostgreSQL built with Tauri 2, Rust and React.
- Saved connections, with passwords in the system password store.
- Object browser and database selector.
- SQL editor with completion, run and cancel.
- Result grid showing up to 1,000 rows per result.
- Confirmation of destructive statements and read-only production sessions.
- Fifteen themes; English (US), Portuguese (Brazil), Spanish and Simplified Chinese.
- CI, contributor and architecture docs, and the MIT license.
- Query planner: `EXPLAIN ANALYZE` of one statement as a step tree with times and, in simple
  cases, an index suggestion. It asks and blocks as Run does.
