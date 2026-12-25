/**
 * How Oracle reads a script: `q'[…]'` quotes strings, `"…"` names, and `;` or a line with `/`
 * ends a statement. PL/SQL and SQL*Plus commands are left as they are.
 */
import { plsql as layout } from "sql-formatter";
import { match, type Dialect, type Token } from "./dialect";

// Anything else blank is left to the lexer, which does not read it.
const SPACE = /[ \t\n\r]+/y;

const LETTER = "A-Za-z_\\u00c0-\\u00d6\\u00d8-\\u00f6\\u00f8-\\u00ff";
const PART = `[${LETTER}\\d$#]`;

const PATTERNS: [Token["kind"], RegExp][] = [
  // A hint is a comment too, and stays where it is among the tokens.
  ["comment", /--[^\n\r]*|\/\*[\s\S]*?\*\//y],
  ["string", /[nN]?[qQ]'(?:\[[\s\S]*?\]'|\{[\s\S]*?\}'|<[\s\S]*?>'|\([\s\S]*?\)'|([^[{<( \t\r\n\ud800-\udfff])[\s\S]*?\1')/y],
  ["string", /[nN]?'(?:''|[^'])*'/y],
  ["other", /"[^"]*"/y],
  ["other", new RegExp(`:(?:${PART}+|"[^"]*")`, "y")],
  ["word", new RegExp(`[${LETTER}]${PART}*`, "y")],
  // A number glued to a name is two things to the server, which a space could change.
  ["other", new RegExp(`(?:\\d+(?:\\.(?!\\.)\\d*)?|\\.\\d+)(?:[eE][+-]?\\d+)?[fFdD]?(?!${PART}|')`, "y")],
  // The old outer join mark is one thing.
  ["other", /\([ \t]*\+[ \t]*\)/y],
  ["other", /\|\||:=|=>|<>|!=|\^=|~=|<=|>=|\*\*|\.\.|[-+*/=<>()[\],;@%]|\.(?!\d)/y],
];

function lex(text: string): { tokens: Token[]; complete: boolean } {
  const tokens: Token[] = [];
  let at = 0;
  while (at < text.length) {
    const space = match(SPACE, text, at);
    if (space) {
      at += space.length;
      continue;
    }
    let kind: Token["kind"] = "other";
    let found: string | null = null;
    for (const [patternKind, pattern] of PATTERNS) {
      found = match(pattern, text, at);
      if (found) {
        kind = patternKind;
        break;
      }
    }
    // An unclosed comment or `q'` must not be read as something else.
    const unclosed = (found === "/" && text[at + 1] === "*") || (kind === "word" && /^n?q$/i.test(found ?? "") && text[at + found!.length] === "'");
    if (!found || unclosed) return { tokens, complete: false };
    tokens.push({ kind, text: found, from: at, to: (at += found.length) });
  }
  return { tokens, complete: true };
}

const words = (list: string) => new Set(list.trim().split(/\s+/));

/** Oracle's reserved words and the other words of a query that cannot be names there. */
const RESERVED = words(`
  access add all alter and any as asc audit between by char check cluster column comment compress
  connect create current date decimal default delete desc distinct drop else exclusive exists file
  float for from grant group having identified immediate in increment index initial insert integer
  intersect into is level like lock long maxextents minus mlslabel mode modify noaudit nocompress
  not nowait null number of offline on online option or order pctfree prior public raw rename
  resource revoke row rowid rownum rows select session set share size smallint start successful
  synonym sysdate table then to trigger uid union unique update user validate values varchar
  varchar2 view whenever where with join left right inner outer full cross natural using case when
  end fetch offset merge matched commit rollback
`);

const startsLine = (text: string, token: Token) => /(?:^|\n)[ \t\r]*$/.test(text.slice(0, token.from));
const endsLine = (text: string, token: Token) => /^[ \t\r]*(?:\n|$)/.test(text.slice(token.to));
/** A `/` alone on its line, which ends a statement. */
const isTerminator = (text: string, token: Token) => token.text === "/" && startsLine(text, token) && endsLine(text, token);

/** The statements and the `/` lines between them, taking turns. */
function split(script: string, tokens: Token[]): string[] {
  const parts: string[] = [];
  let from = 0;
  for (const token of tokens) {
    if (!isTerminator(script, token)) continue;
    const newline = script.indexOf("\n", token.to);
    const end = newline < 0 ? script.length : newline;
    const start = script.lastIndexOf("\n", token.from) + 1;
    parts.push(script.slice(from, start), script.slice(start, end));
    from = end;
  }
  parts.push(script.slice(from));
  return parts;
}

/** What a statement of SQL starts with; anything else may be PL/SQL or a command of SQL*Plus. */
const STATEMENTS = words("select with insert update delete merge create alter drop truncate grant revoke commit rollback savepoint explain comment lock rename purge analyze flashback");
/** What `CREATE` makes that holds PL/SQL, and the words that may come before it. */
const PLSQL = words("function procedure package trigger type library java");
const BEFORE_KIND = words("or replace editionable noneditionable and resolve");

function accepts(script: string, tokens: Token[]): boolean {
  const code = tokens.filter((t) => t.kind !== "comment");
  let first = true;
  for (let i = 0; i < code.length; i++) {
    const token = code[i];
    const word = token.kind === "word" ? token.text.toLowerCase() : "";
    const next = (at: number) => code[at]?.text.toLowerCase() ?? "";
    // PL/SQL declared inside a query.
    if (word === "with" && ["function", "procedure"].includes(next(i + 1))) return false;
    if (first && word === "create") {
      let kind = i + 1;
      while (BEFORE_KIND.has(next(kind))) kind++;
      if (PLSQL.has(next(kind))) return false;
    }
    if (isTerminator(script, token)) {
      first = true;
      continue;
    }
    if (first && token.text !== "(") {
      const set = word === "set" && ["transaction", "role", "constraint", "constraints"].includes(code[i + 1]?.text.toLowerCase());
      if (!STATEMENTS.has(word) && !set) return false;
    }
    first = token.text === ";";
  }
  // These breaks end lines for some readers.
  return !tokens.some((t) => t.kind === "comment" && /[\u0085\u2028\u2029]/.test(t.text));
}

export const oracleDialect: Dialect = {
  sql: layout,
  lex,
  split,
  accepts,
  // The layout must not leave a `/` alone on a line, where it would end the statement.
  keeps: (formatted, tokens) => !tokens.some((t) => isTerminator(formatted, t)),
  // Names keep their case: some, such as the fields of a JSON document, are told apart by it.
  takesCase(tokens, i) {
    const { kind, text } = tokens[i];
    return kind === "word" && tokens[i - 1]?.text !== "." && RESERVED.has(text.toLowerCase());
  },
  spaceMatters: (tokens, i) => i > 0 && [".", "@", "%"].some((mark) => tokens[i].text === mark || tokens[i - 1].text === mark),
};
