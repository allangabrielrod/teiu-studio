/**
 * How SQL Server reads a script: `[…]` and `"…"` quote names, block comments nest and a line
 * with `GO` separates batches, which are formatted one by one.
 */
import { transactsql as layout } from "sql-formatter";
import { match, type Dialect, type Token } from "./dialect";

// Anything else blank is left to the lexer, which does not read it.
const SPACE = /[ \t\n\r]+/y;

// Other letters may be blanks or look-alikes for the server.
const LETTER = "A-Za-z_\\u00c0-\\u00d6\\u00d8-\\u00f6\\u00f8-\\u00ff";
const PART = `[${LETTER}\\d$#@]`;

const PATTERNS: [Token["kind"], RegExp][] = [
  ["comment", /--[^\n\r]*/y],
  ["string", /[nN]?'(?:''|[^'])*'/y],
  ["other", /"(?:""|[^"])*"/y],
  ["other", /\[(?:\]\]|[^\]])*\]/y],
  // Variables and temporary names keep their case.
  ["other", new RegExp(`[@#]${PART}*`, "y")],
  // `$action` is a word too: the layout may change its case, which is then put back.
  ["word", new RegExp(`\\$?[${LETTER}]${PART}*`, "y")],
  // A number glued to a name is two things to the server, which a space could change.
  ["other", new RegExp(`(?:0[xX][\\dA-Fa-f]*|\\$?(?:\\d+(?:\\.\\d*)?|\\.\\d+)(?:[eE][+-]?\\d+)?)(?!${PART})`, "y")],
  ["other", /::|<>|!=|!<|!>|<=|>=|[-+*/%&|^]=|[-+*/%=<>&|^~]|[()[,;:]|\.(?!\d)/y],
];

/** Block comments nest. */
function blockComment(text: string, at: number): string | null {
  const marks = /\/\*|\*\//g;
  marks.lastIndex = at;
  let depth = 0;
  for (let mark = marks.exec(text); mark; mark = marks.exec(text)) {
    depth += mark[0] === "/*" ? 1 : -1;
    if (depth === 0) return text.slice(at, marks.lastIndex);
  }
  return null;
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
    // An unclosed `[` must not be read as punctuation.
    if (!found || found === "[") return { tokens, complete: false };
    tokens.push({ kind, text: found, from: at, to: (at += found.length) });
  }
  return { tokens, complete: true };
}

const words = (list: string) => new Set(list.trim().split(/\s+/));

/**
 * The reserved keywords of Transact-SQL, which cannot be unquoted names, so their case is free.
 * Names are case-sensitive in some databases, so every other word stays as written.
 */
const RESERVED = words(`
  add all alter and any as asc authorization backup begin between break browse bulk by cascade case
  check checkpoint close clustered coalesce collate column commit compute constraint contains
  containstable continue convert create cross current current_date current_time current_timestamp
  current_user cursor database dbcc deallocate declare default delete deny desc disk distinct
  distributed double drop dump else end errlvl escape except exec execute exists exit external
  fetch file fillfactor for foreign freetext freetexttable from full function goto grant group
  having holdlock identity identity_insert identitycol if in index inner insert intersect into is
  join key kill left like lineno load merge national nocheck nonclustered not null nullif of off
  offsets on open opendatasource openquery openrowset openxml option or order outer over percent
  pivot plan precision primary print proc procedure public raiserror read readtext reconfigure
  references replication restore restrict return revert revoke right rollback rowcount rowguidcol
  rule save schema securityaudit select semantickeyphrasetable semanticsimilaritydetailstable
  semanticsimilaritytable session_user set setuser shutdown some statistics system_user table
  tablesample textsize then to top tran transaction trigger truncate try_convert tsequal union
  unique unpivot update updatetext use user values varying view waitfor when where while with
  writetext
`);

const startsLine = (text: string, token: Token) => /(?:^|\n)[ \t\r]*$/.test(text.slice(0, token.from));
const isGo = (token: Token) => token.kind === "word" && token.text.toLowerCase() === "go";

/**
 * The batches and the `GO` lines between them, taking turns: batch, line, batch… `null` when a
 * line starts with `go` and is not clearly a separator.
 */
function split(script: string, tokens: Token[]): string[] | null {
  const parts: string[] = [];
  let from = 0;
  for (const token of tokens) {
    if (!isGo(token) || !startsLine(script, token)) continue;
    const newline = script.indexOf("\n", token.to);
    const end = newline < 0 ? script.length : newline;
    if (!/^(?:[ \t]+\d+)?[ \t]*(?:--[^\r]*)?\r?$/.test(script.slice(token.to, end))) return null;
    const start = script.lastIndexOf("\n", token.from) + 1;
    parts.push(script.slice(from, start), script.slice(start, end));
    from = end;
  }
  parts.push(script.slice(from));
  return parts;
}

export const tsqlDialect: Dialect = {
  sql: layout,
  lex,
  split,
  // A line starting with `:` is a command of `sqlcmd`, and these breaks end lines for some readers.
  accepts: (script, tokens) =>
    !tokens.some((t) => (t.text === ":" && startsLine(script, t)) || (t.kind === "comment" && /[\u0085\u2028\u2029]/.test(t.text))),
  // The layout must not put a `go` of the script where it would separate batches.
  keeps: (formatted, tokens) => !tokens.some((t) => isGo(t) && startsLine(formatted, t)),
  takesCase(tokens, i) {
    const { kind, text } = tokens[i];
    return kind === "word" && tokens[i - 1]?.text !== "." && RESERVED.has(text.toLowerCase());
  },
  spaceMatters: (tokens, i) => i > 0 && (tokens[i].text === "::" || tokens[i - 1].text === "::"),
};
