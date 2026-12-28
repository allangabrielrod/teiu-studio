# PostgreSQL, MySQL, SQL Server and Oracle

- `run_read` takes one `SELECT` in `query`, without comments, that calls only built-in
  functions. Limit it in the engine's own way: `LIMIT`, `TOP` or `FETCH FIRST n ROWS ONLY`.
- `describe_schema` takes `schema` and `table` to narrow the answer. Use them on a large
  database.
- `explain` takes the same `query`. Measuring a plan may run it.
- `run_write` takes one statement in `query` and returns no rows. Only a plain
  `INSERT … VALUES` and an `UPDATE … WHERE` that calls only built-in functions are known to
  remove nothing.
- With hidden columns, a table that has one is read only with plain columns and `*`, with
  joins, conditions, grouping and ordering: no aliases, expressions, subqueries or set
  operations.
- Oracle has no `list_backups`, `backup` or `restore`. SQL Server has no `restore`.
