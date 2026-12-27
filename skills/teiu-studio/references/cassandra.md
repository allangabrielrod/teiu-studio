# Cassandra

- `run_read` takes one CQL `SELECT` in `query`, without comments, that calls only built-in
  functions. CQL has no joins, and filters are limited by the table's keys: read the keys
  with `describe_schema` first.
- `schema` means the keyspace.
- `run_write` takes one CQL statement in `query`.
- There is no `profile`, `list_backups`, `backup` or `restore`.
