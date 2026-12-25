/**
 * Read-only highlighted code. It only wraps runs of the text in colored elements: every
 * character stays, in order, so it is safe where the user approves what will run.
 */
import { highlightTree, tagHighlighter } from "@lezer/highlight";
import { Fragment, useMemo, type ReactNode } from "react";
import type { Engine } from "../../ipc";
import { commentTags, keywordTags, sqlDialect, stringTags } from "./grammar";

/** Longer texts stay plain, so that showing them does not stall the window. */
const LIMIT = 100_000;

interface Token {
  from: number;
  to: number;
  className: string;
}

// `.k` and `.s` are the design's own classes.
const rules = [{ tag: keywordTags, class: "k" }, { tag: stringTags, class: "s" }];
const sqlColors = tagHighlighter([...rules, { tag: commentTags, class: "code-comment" }]);
// A comment the server runs, such as MySQL's `/*! … */`, must not be dimmed.
const guardedColors = tagHighlighter(rules);

function sqlTokens(code: string, engine: Engine, guarded: boolean) {
  const tokens: Token[] = [];
  const tree = sqlDialect(engine).language.parser.parse(code);
  highlightTree(tree, guarded ? guardedColors : sqlColors, (from, to, className) => tokens.push({ from, to, className }));
  return tokens;
}

/** For JSON, and for MongoDB's shell text, which holds JSON. */
function jsonTokens(code: string) {
  const pattern = /("(?:\\.|[^"\\\n])*"?)|((?<![\w$.])(?:-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true\b|false\b|null\b))|[{}[\],:]/g;
  return [...code.matchAll(pattern)].map((match): Token => {
    const [found, string, literal] = match;
    const to = match.index + found.length;
    const key = string && /^\s*:/.test(code.slice(to));
    return { from: match.index, to, className: key ? "tk" : string ? "ts" : literal ? "tn" : "tp" };
  });
}

/** A cut here would part a line break or a character written as two code units. */
const splits = (code: string, at: number) =>
  (code[at - 1] === "\r" && code[at] === "\n") || (/[\uD800-\uDBFF]/.test(code[at - 1] ?? "") && /[\uDC00-\uDFFF]/.test(code[at] ?? ""));

interface Props {
  code: string;
  /** The grammar of this engine's editor. `json` also serves MongoDB; Redis has none. */
  engine?: Engine | "json";
  /** What is shown is about to be approved: nothing in it is dimmed. */
  guarded?: boolean;
  /** How each run of text is written, such as `visible`. */
  show?: (text: string) => ReactNode;
}

export function Code({ code, engine = "postgres", guarded = false, show = (text) => text }: Props) {
  const json = engine === "json" || engine === "mongodb";
  const tokens = useMemo(() => {
    if (code.length > LIMIT || engine === "redis") return [];
    return json ? jsonTokens(code) : sqlTokens(code, engine as Engine, guarded);
  }, [code, engine, guarded, json]);

  const parts: ReactNode[] = [];
  let at = 0;
  const add = (to: number, className?: string) => {
    const end = splits(code, to) ? to - 1 : to;
    if (end <= at) return;
    const text = show(code.slice(at, end));
    parts.push(className ? <span key={at} className={className}>{text}</span> : <Fragment key={at}>{text}</Fragment>);
    at = end;
  };
  for (const token of tokens) {
    add(token.from);
    add(token.to, token.className);
  }
  add(code.length);
  return json ? <span className="code-json">{parts}</span> : <>{parts}</>;
}
