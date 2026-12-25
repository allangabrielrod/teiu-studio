/** What the formatter needs to know about an engine's SQL to leave its meaning alone. */
import type { DialectOptions } from "sql-formatter";

export interface Token {
  kind: "comment" | "string" | "word" | "other";
  text: string;
  from: number;
  to: number;
}

export interface Dialect {
  /** The layout rules of the formatter. */
  sql: DialectOptions;
  /** `complete` is false when something could not be read; `tokens` then stop before it. */
  lex(text: string): { tokens: Token[]; complete: boolean };
  /** False when the script must stay as it is, although it can be read. */
  accepts?(script: string, tokens: Token[]): boolean;
  /**
   * For scripts made of separate batches: the batches and the lines between them, taking turns.
   * `null` when they cannot be told apart. Each batch is formatted on its own.
   */
  split?(script: string, tokens: Token[]): string[] | null;
  /** The script to lay out instead, with what the layout would break put aside; `null` to leave it. */
  shield?(script: string, tokens: Token[]): { script: string; restore(formatted: string): string } | null;
  /** False when the formatted text, lexed as `tokens`, must not replace the original. */
  keeps?(formatted: string, tokens: Token[]): boolean;
  /** Whether token `i` may take the formatter's letter case; otherwise it stays as written. */
  takesCase(tokens: Token[], i: number): boolean;
  /** Whether it changes the meaning to add or remove the space before token `i`. */
  spaceMatters?(tokens: Token[], i: number): boolean;
}

export function match(pattern: RegExp, text: string, at: number): string | null {
  pattern.lastIndex = at;
  return pattern.exec(text)?.[0] ?? null;
}
