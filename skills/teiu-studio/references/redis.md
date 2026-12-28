# Redis

- `run_read` takes one command that only reads keys in `query`, such as `HGETALL user:1`.
- Find keys with `describe_schema` or `sample_rows` and a `pattern`, such as `user:*`. They do
  not promise every key of a large database.
- `run_write` takes one command in `query`.
- `profile` gives the slow log.
- `export` takes `pattern` and the `json` format.
- There is no `er_diagram`, `explain`, `list_backups`, `backup` or `restore`.
