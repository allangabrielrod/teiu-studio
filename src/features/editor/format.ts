/**
 * Formats SQL without changing what it means: the result is compared, token by token, with
 * the original, and discarded when anything but layout and keyword case differs.
 */
import { isolateHistory } from "@codemirror/commands";
import type { EditorState, TransactionSpec } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { formatDialect, postgresql } from "sql-formatter";
import type { Engine } from "../../ipc";
import { usePreferences } from "../settings/preferences";
import { cqlDialect } from "./cqlDialect";
import { match, type Dialect, type Token } from "./dialect";
import { mysqlDialect } from "./mysqlDialect";
import { oracleDialect } from "./oracleDialect";
import { tsqlDialect } from "./tsqlDialect";

export interface FormatOptions {
  /** PostgreSQL when absent. */
  engine?: Engine;
  uppercase?: boolean;
  tabWidth?: number;
  useTabs?: boolean;
}

// Only what PostgreSQL treats as blank: a non-breaking space is part of a name.
const SPACE = /[ \t\n\r\f\v]+/y;

const PATTERNS: [Token["kind"], RegExp][] = [
  ["comment", /--[^\n\r]*/y],
  ["string", /[eE]'(?:\\[\s\S]|''|[^'\\])*'/y],
  ["string", /(?:[bBxXnN]|[uU]&)?'(?:''|[^'])*'/y],
  ["other", /(?:[uU]&)?"(?:""|[^"])*"/y],
  ["other", /\$\d+/y],
  ["word", /[A-Za-z_\u0080-\uffff][\w$\u0080-\uffff]*/y],
  // A number glued to a name is an error, which a space would turn into an alias.
  ["other", /(?:0[xXoObB][\dA-Fa-f_]+|(?:\d[\d_]*(?:\.(?!\.)[\d_]*)?|\.\d[\d_]*)(?:[eE][+-]?\d+)?)(?![\w\u0080-\uffff])/y],
  ["other", /::|:=|\.\.|[()[\],;:]|\.(?!\d)/y],
];

/** Block comments nest in PostgreSQL. */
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

function dollarQuoted(text: string, at: number): string | null {
  const tag = match(/\$(?:[A-Za-z_\u0080-\uffff][\w\u0080-\uffff]*)?\$/y, text, at);
  if (!tag) return null;
  const end = text.indexOf(tag, at + tag.length);
  return end < 0 ? null : text.slice(at, end + tag.length);
}

/** An operator stops before a comment, and only some may end in `+` or `-`. */
function operator(text: string, at: number): string | null {
  let found = match(/[-+*/<>=~!@#^&|`?%]+/y, text, at);
  if (!found) return null;
  const comment = found.search(/--|\/\*/);
  if (comment >= 0) found = found.slice(0, comment);
  if (!/[~!@#^&|`?%]/.test(found)) while (found.length > 1 && /[+-]$/.test(found)) found = found.slice(0, -1);
  return found || null;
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
    let kind: Token["kind"] = "other";
    let found: string | null = null;
    if (text.startsWith("/*", at)) {
      kind = "comment";
      found = blockComment(text, at);
    } else {
      for (const [patternKind, pattern] of PATTERNS) {
        found = match(pattern, text, at);
        if (found) {
          kind = patternKind;
          break;
        }
      }
      // A quote that no pattern closed must not be read as something else.
      found ??= dollarQuoted(text, at) ?? operator(text, at);
    }
    if (!found) return { tokens, complete: false };
    tokens.push({ kind, text: found, from: at, to: (at += found.length) });
  }
  return { tokens, complete: true };
}

const postgresDialect: Dialect = {
  sql: postgresql,
  lex,
  takesCase: (tokens, i) => tokens[i].kind !== "comment",
};

/** An engine without a dialect here is not formatted. */
const dialects: Partial<Record<Engine, Dialect>> = { postgres: postgresDialect, mysql: mysqlDialect, sqlserver: tsqlDialect, oracle: oracleDialect, cassandra: cqlDialect };

function comparable({ kind, text }: Token): string {
  // Unquoted names and keywords are case-insensitive, but only ASCII folds safely.
  if (kind === "word") return text.replace(/[A-Z]+/g, (upper) => upper.toLowerCase());
  // The formatter re-indents block comments; the original text is put back afterwards.
  if (kind === "comment") return text.replace(/\n[ \t]*/g, "\n");
  return text;
}

/** Two strings are joined into one only when a line break separates them. */
function continuations(text: string, tokens: Token[]): string {
  const code = tokens.filter((t) => t.kind !== "comment");
  return code
    .slice(1)
    .map((t, i) => (t.kind === "string" && code[i].kind === "string" ? (/[\n\r]/.test(text.slice(code[i].to, t.from)) ? "n" : "s") : ""))
    .join("");
}

const BLANK_EDGES = /^([ \t\n\r\f\v]*)([\s\S]*?)([ \t\n\r\f\v]*)$/;

/** The formatted script, or `null` when it cannot be formatted safely. */
export function formatSql(script: string, options: FormatOptions = {}): string | null {
  const dialect = dialects[options.engine ?? "postgres"];
  if (!dialect) return null;
  if (!dialect.split) return formatPart(script, dialect, options);
  const whole = dialect.lex(script);
  const parts = whole.complete ? dialect.split(script, whole.tokens) : null;
  if (!parts) return null;
  if (parts.length === 1) return formatPart(script, dialect, options);
  // Batches are at the even places; the lines between them stay as written.
  const formatted = parts.map((part, at) => {
    const [, lead, body, trail] = BLANK_EDGES.exec(part)!;
    if (at % 2 || !body) return part;
    const result = formatPart(body, dialect, options);
    return result === null ? null : lead + result + trail;
  });
  return formatted.includes(null) ? null : formatted.join("");
}

function formatPart(script: string, dialect: Dialect, { uppercase = true, tabWidth = 2, useTabs = false }: FormatOptions): string | null {
  const before = dialect.lex(script);
  if (!before.complete || dialect.accepts?.(script, before.tokens) === false) return null;
  const shielded = dialect.shield ? dialect.shield(script, before.tokens) : { script, restore: (text: string) => text };
  if (!shielded) return null;
  let formatted: string;
  try {
    formatted = shielded.restore(formatDialect(shielded.script, { dialect: dialect.sql, keywordCase: uppercase ? "upper" : "preserve", tabWidth, useTabs }));
  } catch {
    return null;
  }
  const after = dialect.lex(formatted);
  const same =
    after.complete &&
    after.tokens.length === before.tokens.length &&
    before.tokens.every((t, i) => comparable(t) === comparable(after.tokens[i])) &&
    continuations(script, before.tokens) === continuations(formatted, after.tokens) &&
    dialect.keeps?.(formatted, after.tokens) !== false;
  if (!same) return null;

  // From the end, so that the positions still to be used do not move.
  return after.tokens.reduceRight((result, t, i) => {
    if (!dialect.takesCase(before.tokens, i)) result = result.slice(0, t.from) + before.tokens[i].text + result.slice(t.to);
    if (!dialect.spaceMatters?.(before.tokens, i)) return result;
    const glued = before.tokens[i - 1].to === before.tokens[i].from;
    if (glued === (after.tokens[i - 1].to === t.from)) return result;
    return result.slice(0, after.tokens[i - 1].to) + (glued ? "" : " ") + result.slice(t.from);
  }, formatted);
}

/** One undoable edit of the selection, or of the whole script; `null` when nothing changes. */
export function formatChange(state: EditorState, options?: FormatOptions): TransactionSpec | null {
  const doc = state.doc.toString();
  const selection = state.selection.main;
  const [from, to] = selection.empty ? [0, doc.length] : [selection.from, selection.to];
  // A selection that starts or ends inside a string or a comment is not SQL on its own.
  const dialect = dialects[options?.engine ?? "postgres"];
  if (!dialect) return null;
  const { tokens, complete } = dialect.lex(doc);
  const readUpTo = complete ? doc.length : (tokens[tokens.length - 1]?.to ?? 0);
  if (to > readUpTo || tokens.some((t) => [from, to].some((edge) => t.from < edge && edge < t.to))) return null;

  const [, lead, body, trail] = BLANK_EDGES.exec(doc.slice(from, to))!;
  const formatted = formatSql(body, options);
  if (formatted === null || formatted === body) return null;
  const insert = lead + formatted + trail;
  return {
    changes: { from, to, insert },
    selection: selection.empty ? { anchor: Math.min(selection.head, insert.length) } : { anchor: from, head: from + insert.length },
    annotations: isolateHistory.of("full"),
    userEvent: "input.format",
    scrollIntoView: true,
  };
}

/** Formats as chosen in Settings. */
export function formatEditor(view: Pick<EditorView, "state" | "dispatch">, engine?: Engine): void {
  const { uppercaseKeywords, tabWidth, indentWith } = usePreferences.getState().values;
  const change = formatChange(view.state, { engine, uppercase: uppercaseKeywords, tabWidth, useTabs: indentWith === "tabs" });
  if (change) view.dispatch(change);
}

export const formatKey = {
  key: "Mod-Shift-f",
  run: (view: EditorView) => {
    formatEditor(view);
    return true;
  },
};
