/**
 * How MySQL reads a script, with its default `sql_mode`: a backslash escapes inside quotes
 * and `"…"` is a string.
 */
import { mysql as layout } from "sql-formatter";
import { match, type Dialect, type Token } from "./dialect";

const SPACE = /[ \t\n\r\f\v]+/y;

const PATTERNS: [Token["kind"], RegExp][] = [
  // `--` starts a comment only before a blank: `1--1` is a subtraction.
  ["comment", /(?:#|--(?=[\x00-\x20]|$))[^\n]*/y],
  ["string", /[xXbBnN]?'(?:\\[\s\S]|''|[^'\\])*'/y],
  ["string", /"(?:\\[\s\S]|""|[^"\\])*"/y],
  ["other", /`(?:``|[^`])*`/y],
  // User and system variables, and the host of `user@host`.
  ["other", /@@?(?:[\w$.\u0080-\uffff]+|'(?:\\[\s\S]|''|[^'\\])*'|"(?:\\[\s\S]|""|[^"\\])*"|`(?:``|[^`])*`)/y],
  // A name may start with a digit; such a name is not read, so its script stays as it is.
  ["other", /(?:0x[\dA-Fa-f]+|0b[01]+|(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)(?![\w$\u0080-\uffff])/y],
  ["word", /[A-Za-z_$\u0080-\uffff][\w$\u0080-\uffff]*/y],
  ["other", /[()[\]{},;?]|\.(?!\d)/y],
  ["other", /<=>|->>|->|<=|>=|<>|!=|:=|::|\|\||&&|<<|>>|[-+*/%=<>!&|^~:]/y],
];

/**
 * `/*!…*\/` and `/*+…*\/` are read by the server as code, where a quoted `*\/` does not end
 * them. They are kept only when both readings end in the same place.
 */
function blockComment(text: string, at: number): string | null {
  const end = text.indexOf("*/", at + 2);
  if (end < 0) return null;
  const found = text.slice(at, end + 2);
  const code = /^\/\*(?:M?!|\+)/.exec(found)?.[0];
  if (code) {
    const body = lex(found.slice(code.length, -2));
    if (!body.complete || body.tokens.some((t) => t.kind === "comment")) return null;
  }
  return found;
}

function lex(text: string): { tokens: Token[]; complete: boolean } {
  const tokens: Token[] = [];
  let at = 0;
  while (at < text.length) {
    const space = match(SPACE, text, at);
    if (space) {
      at += space.length;
      continue;
    }
    let kind: Token["kind"] = "comment";
    let found: string | null = null;
    if (text.startsWith("/*", at)) found = blockComment(text, at);
    else {
      for (const [patternKind, pattern] of PATTERNS) {
        found = match(pattern, text, at);
        if (found) {
          kind = patternKind;
          break;
        }
      }
    }
    if (!found) return { tokens, complete: false };
    tokens.push({ kind, text: found, from: at, to: (at += found.length) });
  }
  return { tokens, complete: true };
}

const words = (list: string) => new Set(list.trim().split(/\s+/));

/**
 * Words that cannot be unquoted names, so their case is free. Table names are case-sensitive on
 * some servers, so every other word stays as written. Words reserved only since MySQL 8.0 are
 * left out, for older servers accept them as names.
 */
const RESERVED = words(`
  accessible add all alter analyze and as asc asensitive before between bigint binary blob both by
  call cascade case change char character check collate column condition constraint continue
  convert create cross current_date current_time current_timestamp current_user cursor database
  databases day_hour day_microsecond day_minute day_second dec decimal declare default delayed
  delete desc describe deterministic distinct distinctrow div double drop dual each else elseif
  enclosed escaped exists exit explain false fetch float float4 float8 for force foreign from
  fulltext generated get grant group having high_priority hour_microsecond hour_minute hour_second
  if ignore in index infile inner inout insensitive insert int int1 int2 int3 int4 int8 integer
  interval into is iterate join key keys kill leading leave left like limit linear lines load
  localtime localtimestamp lock long longblob longtext loop low_priority match maxvalue mediumblob
  mediumint mediumtext middleint minute_microsecond minute_second mod modifies natural not
  no_write_to_binlog null numeric on optimize option optionally or order out outer outfile
  partition precision primary procedure purge range read reads read_write real references regexp
  release rename repeat replace require resignal restrict return revoke right rlike schema schemas
  second_microsecond select sensitive separator set show signal smallint spatial specific sql
  sqlexception sqlstate sqlwarning sql_big_result sql_calc_found_rows sql_small_result ssl
  starting stored straight_join table terminated then tinyblob tinyint tinytext to trailing
  trigger true undo union unique unlock unsigned update usage use using utc_date utc_time
  utc_timestamp values varbinary varchar varcharacter varying virtual when where while with write
  xor year_month zerofill
`);

/** Built-in only when `(` touches the name; apart from it, a stored function or an error. */
const GLUED_FUNCTIONS = words(`
  adddate bit_and bit_or bit_xor cast count curdate curtime date_add date_sub extract
  group_concat max mid min now position session_user std stddev stddev_pop stddev_samp subdate
  substr substring sum sysdate system_user trim var_pop var_samp variance
`);

const word = (token: Token | undefined) => (token?.kind === "word" ? token.text.toLowerCase() : "");

/** Whether token `i` closes a `CASE`: `end` is not reserved, and may be a table elsewhere. */
function endsCase(tokens: Token[], i: number): boolean {
  const open: number[] = [];
  let depth = 0;
  for (let at = 0; at <= i; at++) {
    const { text } = tokens[at];
    if (text === "(") depth++;
    else if (text === ")") depth--;
    else if (word(tokens[at]) === "case" && tokens[at - 1]?.text !== ".") open.push(depth);
    else if (word(tokens[at]) === "end" && tokens[at + 1]?.text !== "." && open[open.length - 1] === depth) {
      open.pop();
      if (at === i) return true;
    }
  }
  return false;
}

export const mysqlDialect: Dialect = {
  sql: layout,
  lex,
  // `DELIMITER` changes where statements end, which the layout does not follow.
  accepts: (script, tokens) =>
    !tokens.some((t) => word(t) === "delimiter" && /(?:^|\n)[ \t]*$/.test(script.slice(0, t.from))),
  takesCase(tokens, i) {
    const name = word(tokens[i]);
    if (!name || tokens[i - 1]?.text === ".") return false;
    if (name === "end") return endsCase(tokens, i);
    if (name === "offset") return word(tokens[i - 2]) === "limit";
    return RESERVED.has(name);
  },
  spaceMatters(tokens, i) {
    const [before, token] = [tokens[i - 1], tokens[i]];
    if (!before) return false;
    if (token.text === "(") return GLUED_FUNCTIONS.has(word(before));
    // `user@host`, and a quoted name after `@@session.`.
    if (token.text.startsWith("@")) return before.kind === "word" || before.kind === "string" || before.text.startsWith("`");
    return before.text.startsWith("@") && before.text.endsWith(".");
  },
};
