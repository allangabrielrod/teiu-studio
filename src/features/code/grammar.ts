/** The SQL grammar of each engine and the token colors, shared by the editor and by `Code`. */
import { Cassandra, MSSQL, MySQL, PLSQL, PostgreSQL } from "@codemirror/lang-sql";
import { tags } from "@lezer/highlight";
import type { Engine } from "../../ipc";

export const sqlDialect = (engine: Engine) =>
  engine === "mysql" ? MySQL : engine === "sqlserver" ? MSSQL : engine === "oracle" ? PLSQL : engine === "cassandra" ? Cassandra : PostgreSQL;

export const keywordTags = [tags.keyword];
export const stringTags = [tags.string, tags.special(tags.string)];
export const commentTags = [tags.comment];
