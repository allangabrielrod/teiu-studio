# MongoDB

- There is no SQL. `run_read` and `explain` take `find`: `database`, `collection` and,
  optionally, `filter`, `sort`, `projection` and `skip`, the middle ones as extended JSON
  text, such as `{"stock": {"$gt": 0}}`. There is no aggregation.
- `describe_schema` lists databases and collections. With `database` and `collection`, it
  gives that collection's fields and indexes.
- Use `projection` to ask only for the fields you need.
- `run_write` takes `change`, on one document: `database`, `collection` and `operation`
  (`insert`, `replace` or `delete`). `document` is the new document. `original` is the
  document to replace or delete, exactly as it was read.
- With hidden fields, only inserts are accepted.
- There is no `er_diagram`.
