/**
 * How CQL reads a script. The formatter has no CQL of its own, so this takes its plain SQL and
 * adds what CQL writes differently.
 */
import { sql, type DialectOptions } from "sql-formatter";
import { match, type Dialect, type Token } from "./dialect";

const SPACE = /[ \t\n\r\f\v]+/y;

const UUID = String.raw`[\dA-Fa-f]{8}-[\dA-Fa-f]{4}-[\dA-Fa-f]{4}-[\dA-Fa-f]{4}-[\dA-Fa-f]{12}`;
/** `1mo2d3h`, which the plain SQL lexer reads as a number and something else. */
const DURATION = String.raw`(?:\d+(?:y|mo|w|d|h|ms|us|µs|ns|m|s))+`;

const WHOLE = new RegExp(`^(?:${UUID}|${DURATION})$`, "i");

const PATTERNS: [Token["kind"], RegExp][] = [
  ["comment", /(?:--|\/\/)[^\n\r]*/y],
  ["comment", /\/\*[\s\S]*?\*\//y],
  ["string", /'(?:''|[^'])*'/y],
  ["string", /\$\$[\s\S]*?\$\$/y],
  ["other", /"(?:""|[^"])*"/y],
  ["other", new RegExp(UUID, "y")],
  ["other", new RegExp(`(?:0[xX][\\dA-Fa-f]*|${DURATION}|\\d+(?:\\.\\d+)?(?:[eE][+-]?\\d+)?)(?![\\w])`, "iy")],
  ["word", /[A-Za-z_]\w*/y],
  ["other", /<=|>=|!=|[()[\]{},;:?.=<>+\-*/%]/y],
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
    // An unclosed comment must not be read as an operator.
    for (const [patternKind, pattern] of PATTERNS) {
      found = match(pattern, text, at);
      if (found) {
        kind = patternKind;
        break;
      }
    }
    if (!found || (found === "/" && text[at + 1] === "*")) return { tokens, complete: false };
    tokens.push({ kind, text: found, from: at, to: (at += found.length) });
  }
  return { tokens, complete: true };
}

const options = sql.tokenizerOptions;
const cql: DialectOptions = {
  name: "cql",
  formatOptions: sql.formatOptions,
  tokenizerOptions: {
    ...options,
    reservedClauses: [...options.reservedClauses, "ALLOW FILTERING", "BEGIN BATCH", "BEGIN UNLOGGED BATCH", "BEGIN COUNTER BATCH", "APPLY BATCH"],
    lineCommentTypes: ["--", "//"],
    extraParens: ["[]", "{}"],
    operators: [...(options.operators ?? []), ":"],
    paramTypes: { positional: true },
  },
};

/** Words that cannot be unquoted names, so their case is free. */
const RESERVED = new Set(
  `add allow alter and apply asc authorize batch begin by columnfamily create delete desc describe
  drop entries execute from full grant if in index infinity insert into is keyspace limit modify nan
  norecursive not null of on or order primary rename replace revoke schema select set table to token
  truncate unlogged update use using values view where with filtering counter clustering unique
  true false ttl timestamp materialized`.split(/\s+/),
);

const word = (token: Token | undefined) => (token?.kind === "word" ? token.text.toLowerCase() : "");

export const cqlDialect: Dialect = {
  sql: cql,
  lex,
  // The plain SQL lexer cuts a UUID and a duration apart, so words stand in for them.
  shield(script, tokens) {
    if (script.includes("__cql")) return null;
    const kept = tokens.filter((t) => t.kind === "other" && WHOLE.test(t.text));
    const hidden = kept.reduceRight((text, t, i) => text.slice(0, t.from) + `__cql${i}__` + text.slice(t.to), script);
    return { script: hidden, restore: (formatted) => formatted.replace(/__cql(\d+)__/g, (_, i) => kept[Number(i)].text) };
  },
  takesCase(tokens, i) {
    const name = word(tokens[i]);
    if (!name || tokens[i - 1]?.text === ".") return false;
    if (name === "key") return ["primary", "partition"].includes(word(tokens[i - 1]));
    if (name === "exists") return ["if", "not"].includes(word(tokens[i - 1]));
    // Names that are also keywords elsewhere in a statement stay as written.
    if (name === "timestamp" || name === "ttl") return word(tokens[i - 1]) === "using";
    return RESERVED.has(name);
  },
  // `frozen<list<int>>`, `l[0]` and `count(*)` keep the spacing they were written with.
  spaceMatters(tokens, i) {
    const text = tokens[i].text;
    const before = tokens[i - 1]?.text;
    return ["(", "[", "<", ">"].includes(text) || ["<", ":", "-"].includes(before ?? "");
  },
};
