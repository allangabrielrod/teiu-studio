/// <reference types="vite/client" />
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { catalogs, languages } from ".";

const interfaceFiles = import.meta.glob<string>(["/src/**/*.{ts,tsx}", "!/src/**/*.test.{ts,tsx}", "!/src/i18n/**"], { query: "?raw", import: "default", eager: true });
const backendFiles = import.meta.glob<string>([
  "/src-tauri/src/**/*.rs",
  "!/src-tauri/src/**/tests.rs",
  // What these say goes to AI assistants, in English, not to the interface.
  "!/src-tauri/src/mcp/{server,service,sql,hidden,files,library,backups}.rs",
  "!/src-tauri/src/mcp/{engines,sql}/*.rs",
], { query: "?raw", import: "default", eager: true });

/** Reads as words for a person: capitalized or starting with a placeholder or a tool's name. */
const sentence = (text: string) => /^([A-ZÚ][a-zú’'-]*|\{\d\}|psql|pg_\w+),? \S/.test(text);

/** Sentence-like text that is not shown as interface text. */
const notShown = new Set([
  // Names.
  "Teiú Studio",
  "Teiu Studio",
  // Keys of PostgreSQL's EXPLAIN output.
  "Node Type",
  "Actual Total Time",
  "Actual Loops",
  "Actual Rows",
  "Rows Removed by Filter",
  "Workers Launched",
  "Relation Name",
  "Index Name",
  "Join Type",
  "Index Cond",
  "Hash Cond",
  "Merge Cond",
  "Join Filter",
  "Sort Key",
  "Sort Space Type",
  "Execution Time",
  // PostgreSQL's names of plan steps.
  "Seq Scan",
  "Index Scan",
  "Index Only Scan",
  "Bitmap Index Scan",
  "Bitmap Heap Scan",
  "Nested Loop",
  "Hash Join",
  "Merge Join",
  "Incremental Sort",
  "Gather Merge",
  "Subquery Scan",
  // SQL Server's names of plan steps, and of the column that carries a plan.
  "Clustered Index Delete",
  "Clustered Index Insert",
  "Clustered Index Merge",
  "Clustered Index Scan",
  "Clustered Index Seek",
  "Clustered Index Update",
  "Hash Match",
  "Index Seek",
  "Key Lookup",
  "Nested Loops",
  "Stream Aggregate",
  "Table Delete",
  "Table Insert",
  "Table Merge",
  "Table Scan",
  "Table Spool",
  "Table Update",
  "Microsoft SQL Server 2005 XML Showplan",
  // Names of fonts and of systems.
  // An example of a Redis key.
  "user:1002",
  "Fira Code",
  "JetBrains Mono",
  "Source Code Pro",
  "IBM Plex Mono",
  "Windows, Linux, macOS",
  // Only logged: the app icon is decoration, and its failure is not reported.
  "The app icon must be a PNG image.",
  "Not on the main thread.",
  "The icon could not be read.",
  // Names, units and SQL written in the markup.
  "PostgreSQL",
  "PostgreSQL ·",
  "SQL",
  "CSV",
  "JSON",
  "NULL",
  "SELECT",
  "FROM",
  "caatinga;",
  // The SQL sample of the editor font preview.
  "'Recife'",
  "'void'",
  "data-&gt;&gt;'city' &lt;&gt;",
  "id, total, status",
  "orders",
  "status !=",
  "total &gt;= 100",
  "UTF-8",
  "ms",
  "ms ·",
  // Folders where the PostgreSQL tools are looked for.
  "Program Files/PostgreSQL",
  "Program Files/pgAdmin 4",
  // MySQL's names of plan steps, left as the server words them, like PostgreSQL's.
  "Delete from {target}",
  "Update {target}",
  "Table scan on {table}",
  "Index scan on {table}{using}",
  "Index range scan on {table}{using}",
  "Index lookup on {table}{using}",
  // Where the MySQL tools are looked for.
  "Program Files/MySQL",
  // Where the MongoDB tools are looked for, and an example of index keys.
  "Program Files/MongoDB/Tools",
  '{ "field": 1 }',
  // Shortcut keys.
  "Shift F",
  // Section names of the freedesktop.org mimeapps.list.
  "Default Applications",
  "Added Associations",
  "Removed Associations",
  // A product's name.
  "Azure SQL",
]);

/** Every language but English, which is the source. */
const translations = languages.slice(1).map((language) => language.id);

const translated = (key: string) => translations.every((id) => key in catalogs[id]);

const placeholders = (text: string) => (text.match(/\{\d+\}/g) ?? []).sort().join();

const missing = (texts: string[]) => [...new Set(texts)].filter((text) => !notShown.has(text) && !translated(text)).sort();

/** Attributes whose value a person reads. */
const spoken = new Set(["title", "aria-label", "placeholder", "alt"]);

/** The literals of one interface file: the keys given to `t()`, what is written in the markup and every sentence. */
function interfaceTexts([path, source]: [string, string]): string[] {
  const texts: string[] = [];
  const literals = (node: ts.Node) => {
    if (ts.isStringLiteralLike(node)) texts.push(node.text);
    else if (ts.isConditionalExpression(node)) [node.whenTrue, node.whenFalse].forEach(literals);
  };
  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const name = node.expression.text;
      const key = node.arguments[name === "translate" ? 1 : 0];
      if ((name === "t" || name === "translate") && key) literals(key);
    }
    if (ts.isStringLiteralLike(node) && sentence(node.text)) texts.push(node.text);
    if (ts.isJsxText(node) && /[A-Za-z]{2}/.test(node.text)) texts.push(node.text.trim());
    if (ts.isJsxAttribute(node) && spoken.has(node.name.getText()) && node.initializer) {
      const value = ts.isJsxExpression(node.initializer) ? node.initializer.expression : node.initializer;
      // A template that is not passed to `t()` puts its English words on screen as they are.
      if (value && ts.isStringLiteralLike(value) && value.text) texts.push(value.text);
      if (value && ts.isTemplateExpression(value) && /[A-Za-z]{2}/.test(value.head.text)) texts.push(value.getText());
    }
    ts.forEachChild(node, visit);
  };
  visit(ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true));
  return texts;
}

/** The sentences written in one backend file, outside its comments and tests. */
function backendTexts(source: string): string[] {
  const code = source.split(/#\[cfg\(test\)\]\s*mod /)[0];
  // Comments and characters are matched too, so a quote inside one does not open a string.
  const tokens = code.match(/\/\/[^\n]*|'(?:\\.|[^'\\])'|r#"[\s\S]*?"#|"(?:\\[\s\S]|[^"\\])*"/g) ?? [];
  return tokens
    .filter((token) => token.startsWith('"'))
    .map((token) => token.slice(1, -1).replace(/\\\n\s*/g, "").replace(/\\(.)/g, "$1"))
    .filter((text) => sentence(text) || text.includes("{0}"));
}

describe("translations", () => {
  it("cover the text written in the interface", () => {
    // Act
    const found = missing(Object.entries(interfaceFiles).flatMap(interfaceTexts));

    // Assert
    expect(found).toEqual([]);
  });

  it("cover the messages written in the backend", () => {
    // Act
    const found = missing(Object.values(backendFiles).flatMap(backendTexts));

    // Assert
    expect(found).toEqual([]);
  });

  it.each(translations)("have every text in %s that another language has", (id) => {
    // Arrange
    const keys = new Set(translations.flatMap((other) => Object.keys(catalogs[other])));

    // Act
    const lacking = [...keys].filter((key) => !(key in catalogs[id]));

    // Assert
    expect(lacking).toEqual([]);
  });

  it.each(translations)("keep the placeholders in %s", (id) => {
    // Act
    const broken = Object.entries(catalogs[id]).filter(([key, text]) => placeholders(text) !== placeholders(key));

    // Assert
    expect(broken).toEqual([]);
  });
});
