import { useEffect, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api, toDbError, type Profile, type DbError, type TreeNode } from "../../ipc";
import { tableKey } from "../table/store";
import { useDocuments } from "../documents/store";
import { openKeys } from "../keys/request";
import { nodeKey, useTreeMemory } from "./memory";
import { errorMessage } from "../../app/errors";
import { engineOf, worksWith } from "../../app/engines";

const server = { kind: "server" };

interface Menu { id: string; top: number }

export function ObjectTree() {
  const t = useT();
  const { connections, show, treeVersion, connected, open, close, refresh, duplicate, askDelete } = useApp();
  const [menu, setMenu] = useState<Menu | null>(null);

  const openMenu = (id: string, event: React.MouseEvent<HTMLElement>) => {
    event.preventDefault();
    const list = event.currentTarget.closest(".side")!.getBoundingClientRect();
    setMenu({ id, top: Math.min(event.clientY - list.top, list.height - 200) });
  };

  const item = (label: string, action: () => void, className = "") => (
    <button role="menuitem" className={className} onClick={() => { setMenu(null); action(); }}>{t(label)}</button>
  );

  return (
    <aside className="side dbtree" aria-label={t("Object browser")} style={{ position: "relative" }}>
      <div className="cap">{t("Connections")}</div>
      <div className="nodes">
        {connections.map((c) => (
          // A new key forgets what was loaded.
          <Server key={`${c.id}:${treeVersion[c.id] ?? 0}`} profile={c} onMenu={openMenu} />
        ))}
      </div>
      {menu && (
        <>
          <button className="mback" aria-label={t("Close menu")} onClick={() => setMenu(null)} />
          <div className="cmenu" role="menu" style={{ top: menu.top }}>
            {item("Edit connection", () => show({ name: "form", id: menu.id }))}
            {item("Duplicate", () => void duplicate(menu.id))}
            {connected[menu.id] && item("Refresh", () => refresh(menu.id))}
            {connected[menu.id] ? item("Disconnect", () => void close(menu.id)) : item("Connect", () => void open(menu.id))}
            {item("Delete connection…", () => askDelete(menu.id), "bad")}
          </div>
        </>
      )}
      <button className="btn" style={{ marginTop: 8, justifyContent: "center", flex: "none" }} onClick={() => show({ name: "form", id: null })}>
        {t("New connection")}
      </button>
    </aside>
  );
}

function Server({ profile, onMenu }: { profile: Profile; onMenu(id: string, e: React.MouseEvent<HTMLElement>): void }) {
  const t = useT();
  const active = useApp((s) => s.activeId === profile.id);
  const connected = useApp((s) => !!s.connected[profile.id]);
  const open = useApp((s) => s.open);
  // Until it is opened or closed here, only the current connection is open.
  const [expanded, setExpanded] = useOpen(profile.id, nodeKey(server), active);
  const shown = connected && expanded;
  const connect = () => { setExpanded(true); void open(profile.id); };
  return (
    <>
      <div className={`node ${active ? "on" : ""}`} onContextMenu={(e) => onMenu(profile.id, e)}>
        <button className="tw" aria-expanded={shown} aria-label={profile.name} onClick={() => (connected ? setExpanded(!expanded) : connect())}>
          {shown ? "▾" : "▸"}
        </button>
        <button className="label" onClick={connect}>
          <span className={`ic srv db-${engineOf(profile).badge}`} role="img" aria-label={engineOf(profile).name} />
          <span className="nm">{profile.name}</span>
        </button>
        <button className="more" aria-label={profile.name} title={t("Connection options")} onClick={(e) => onMenu(profile.id, e)}>⋯</button>
      </div>
      {shown && <Children connectionId={profile.id} parent={server} depth={1} />}
    </>
  );
}

/** Whether a node is open, remembered between runs. */
function useOpen(connectionId: string, key: string, fallback = false) {
  const open = useTreeMemory((s) => s.open[connectionId]?.[key] ?? fallback);
  const setOpen = useTreeMemory((s) => s.setOpen);
  return [open, (value: boolean) => setOpen(connectionId, key, value)] as const;
}

type Loaded = TreeNode[] | { error: DbError } | null;

/** Loads one level the first time it is shown. */
function Children({ connectionId, parent, depth }: { connectionId: string; parent: TreeNode["node"]; depth: number }) {
  const t = useT();
  const [nodes, setNodes] = useState<Loaded>(null);
  useEffect(() => {
    api.treeChildren(connectionId, parent).then(setNodes, (e) => setNodes({ error: toDbError(e) }));
  }, [connectionId, parent]);
  const pad = { paddingLeft: depth * 12 + 16 };
  if (nodes === null) return <div className="node" style={pad}><span className="note">…</span></div>;
  if ("error" in nodes) {
    const message = errorMessage(t, nodes.error);
    return <div className="node" style={pad} title={message}><span className="note">{message}</span></div>;
  }
  return nodes.map((n) => <Item key={`${n.node.kind}:${n.label}`} connectionId={connectionId} item={n} depth={depth} />);
}

function Item({ connectionId, item, depth }: { connectionId: string; item: TreeNode; depth: number }) {
  const t = useT();
  const [open, setExpanded] = useOpen(connectionId, nodeKey(item.node));
  const expanded = item.expandable && open;
  const toggle = () => item.expandable && setExpanded(!expanded);
  const openTable = useApp((s) => s.openTable);
  const { kind, database, schema, name } = item.node;
  // Elsewhere a table only opens in the tree: there is no table screen for it.
  const editable = useApp((s) => worksWith(engineOf(s.connections.find((c) => c.id === connectionId)), "table"));
  const table = editable && !item.dir && kind === "table" ? { connectionId, database: database!, schema: schema!, name: name! } : null;
  // A key, or the keys that share a prefix, open in the keys screen.
  const keys = (kind === "key" || kind === "prefix") && !!database && !!name;
  const collection = !item.dir && (kind === "collection" || kind === "docview")
    ? { connectionId, database: database!, name: name!, view: kind === "docview" }
    : null;
  const selected = useDocuments(
    (s) => !!collection && s.selected?.connectionId === connectionId && s.selected.database === database && s.selected.name === name,
  );
  const openCollection = () => {
    useDocuments.getState().select(collection!);
    void useApp.getState().open(connectionId);
  };
  const pick = () => {
    if (table) void openTable(table);
    else if (keys) void openKeys(connectionId, database, kind === "key" ? { key: name } : { prefix: name });
    else if (collection) openCollection();
    else toggle();
  };
  const shown = useApp(
    (s) => !!table && s.screen.name === "table" && tableKey(s.screen.table) === tableKey(table),
  );
  const label = item.dir ? t(item.label) : item.label;
  return (
    <>
      <div className={`node ${shown || selected ? "on" : ""}`} style={{ paddingLeft: depth * 12 }}>
        <button className="tw" tabIndex={item.expandable ? 0 : -1} aria-expanded={item.expandable ? expanded : undefined} aria-label={label} onClick={toggle}>
          {item.expandable ? (expanded ? "▾" : "▸") : ""}
        </button>
        <button className="label" onClick={pick} title={label}>
          <span className={`ic i-${item.icon} ${item.dir ? "dir" : ""}`} aria-hidden="true" />
          <span className="nm">{label}</span>
        </button>
      </div>
      {expanded && <Children connectionId={connectionId} parent={item.node} depth={depth + 1} />}
    </>
  );
}
