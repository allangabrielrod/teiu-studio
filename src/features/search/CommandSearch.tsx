import { useEffect, useState } from "react";
import { engineOf, worksWith } from "../../app/engines";
import { screens } from "../../app/screens";
import { opensSearch } from "../../app/shortcuts";
import { useActive, useApp, useDatabaseName, useT, type ToolName } from "../../app/store";
import { useSaved } from "../saved/saved";
import { openUsers } from "../users/open";
import { search, type Result } from "./search";

/** The commands that open a screen, in the order of the design. */
const commands: [string, ToolName][] = [
  ["Explain a plan", "plan"],
  ["Open profiler", "profiler"],
  ["Back up or restore", "backup"],
  ["Import or export", "transfer"],
  ["Query history", "history"],
  ["ER diagram", "diagram"],
  ["AI access (MCP)", "mcp"],
  ["Settings and themes", "settings"],
];

/** Keys the app or the webview would act on behind the search. */
const appKeys = ["e", "s", "t", ",", "enter"];

function useResults(): Result[] {
  const t = useT();
  const { connections, completion, open, openTable, openSaved, show, newTab } = useApp();
  const active = useActive();
  const database = useDatabaseName();
  const library = useSaved();
  const engine = engineOf(active);
  // A table opens in the table screen, which not every engine has.
  const tables = (active && worksWith(engine, "table") && completion[active.id]) || [];

  const command = (label: string, run: () => void): Result => ({ key: label, label: t(label), kind: t("Command"), open: run });

  return [
    ...connections.map((c) => ({ key: c.id, label: c.name, kind: t("Connection"), open: () => void open(c.id) })),
    ...tables
      .filter((table) => !table.view)
      .map(({ schema, table }) => ({
        key: JSON.stringify([schema, table]),
        label: schema === "public" ? table : `${schema}.${table}`,
        kind: t("Table"),
        // A MySQL schema is a database, and the table's one is picked to open it.
        open: () => void openTable({ connectionId: active!.id, database: engine.id === "mysql" || engine.id === "cassandra" ? schema : database, schema, name: table }),
      })),
    ...(library?.queries ?? []).map((q) => ({ key: q.id, label: q.name, kind: t("Saved query"), open: () => void openSaved(q) })),
    // Without a connection the workspace is the welcome screen, with nowhere to write a query.
    ...(connections.length > 0 ? [command("New query", () => { newTab(); show({ name: "workspace" }); })] : []),
    command("New connection", () => show({ name: "form", id: null })),
    ...commands.filter(([, name]) => screens[name] && worksWith(engine, name)).map(([label, name]) => command(label, () => show({ name }))),
    ...(active && worksWith(engine, "users")
      ? [
          command("Users and permissions", () => void openUsers(active.id, { scope: "users" })),
          command("Groups and members", () => void openUsers(active.id, { scope: "groups" })),
        ]
      : []),
  ];
}

export function CommandSearch() {
  const searching = useApp((s) => s.searching);
  return searching ? <Palette /> : null;
}

function Palette() {
  const t = useT();
  const setSearching = useApp((s) => s.setSearching);
  const [text, setText] = useState("");
  const [at, setAt] = useState(0);
  // Read before the input takes the focus.
  const [previous] = useState(() => document.activeElement as HTMLElement | null);
  const found = search(useResults(), text);
  // The list may have shrunk since the selection was made.
  const selected = Math.min(at, Math.max(found.length - 1, 0));

  const close = () => setSearching(false);
  const choose = (result: Result) => {
    close();
    result.open();
  };

  // Gives the focus back, unless what was opened takes it.
  useEffect(
    () => () => {
      if (document.activeElement === document.body && previous?.isConnected) previous.focus();
    },
    [previous],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A dialog that appeared meanwhile, such as a confirmation, takes over.
      if (document.querySelector(".veil")) return close();
      if (e.isComposing) return;
      const mod = e.metaKey || e.ctrlKey;
      if (mod && !opensSearch(e)) {
        // Editing keys keep their default action.
        e.stopPropagation();
        if (appKeys.includes(e.key.toLowerCase())) e.preventDefault();
        return;
      }
      if (!mod && !["Escape", "ArrowDown", "ArrowUp", "Enter", "Tab"].includes(e.key)) return;
      e.preventDefault();
      e.stopPropagation();
      if (mod || e.key === "Escape") close();
      else if (e.key === "Enter") {
        if (found[selected]) choose(found[selected]);
      } else if (e.key !== "Tab" && found.length > 0) {
        setAt((selected + (e.key === "ArrowDown" ? 1 : found.length - 1)) % found.length);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });

  return (
    <div className="pal">
      <button className="palbg" aria-label={t("Close search")} tabIndex={-1} onClick={close} />
      <div className="palbox" role="dialog" aria-modal="true" aria-label={t("Search")}>
        <input
          role="combobox"
          aria-label={t("Search")}
          aria-expanded="true"
          aria-controls="palette-results"
          aria-activedescendant={found[selected] ? `palette-${selected}` : undefined}
          placeholder={t("Search tables, queries, commands")}
          value={text}
          onChange={(e) => { setText(e.target.value); setAt(0); }}
          autoFocus
        />
        <div id="palette-results" role="listbox">
          {found.map((result, i) => (
            <a
              key={`${result.kind}:${result.key}`}
              id={`palette-${i}`}
              role="option"
              aria-selected={i === selected}
              className={i === selected ? "on" : undefined}
              onMouseMove={() => setAt(i)}
              onClick={() => choose(result)}
            >
              {result.label}
              <small>{result.kind}</small>
            </a>
          ))}
        </div>
        {found.length === 0 && <div className="mu palnone">{t("Nothing matches.")}</div>}
        <div className="palfoot">{t("↑ ↓ to choose · Enter to open · Esc to close")}</div>
      </div>
    </div>
  );
}
