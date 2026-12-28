import { useEffect, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api, toDbError, type Profile, type DbError, type TreeNode } from "../../ipc";
import { tableKey } from "../table/store";
import { useDocuments } from "../documents/store";
import { openKeys } from "../keys/request";
import { nodeKey, useTreeMemory } from "./memory";
import { errorMessage } from "../../app/errors";
import { engineOf, worksWith } from "../../app/engines";
import { askDrop, copyName, newQueryFor, openObject, exportDumpOf } from "../objects/actions";
import { isObjectKind, objectId, useObjects, type DbObject } from "../objects/store";
import { matches, type Loaded as Cache } from "./filter";
import { openUsers, usersView } from "../users/open";

const server = { kind: "server" };

interface Menu { id: string; top: number; object?: DbObject }
type OpenMenu = (id: string, e: React.MouseEvent<HTMLElement>, object?: DbObject) => void;

export function ObjectTree() {
  const t = useT();
  const { connections, show, treeVersion, connected, open, close, refresh, duplicate, askDelete } = useApp();
  const [menu, setMenu] = useState<Menu | null>(null);

  const [filter, setFilter] = useState("");
  const query = filter.trim().toLowerCase();

  const openMenu: OpenMenu = (id, event, object) => {
    event.preventDefault();
    const list = event.currentTarget.closest(".side")!.getBoundingClientRect();
    setMenu({ id, object, top: Math.min(event.clientY - list.top, list.height - (object ? 250 : 200)) });
  };

  const item = (label: string, action: () => void, className = "") => (
    <button role="menuitem" className={className} onClick={() => { setMenu(null); action(); }}>{t(label)}</button>
  );

  return (
    <aside className="side dbtree" aria-label={t("Object browser")} style={{ position: "relative" }}>
      <div className="cap">{t("Connections")}</div>
      <input type="search" className="tree-filter" aria-label={t("Filter objects")} placeholder={t("Filter objects")} title={t("Only loaded nodes are searched")} value={filter} onChange={(e) => setFilter(e.target.value)} />
      <div className="nodes">
        {connections.map((c) => (
          // A new key forgets what was loaded.
          <Server key={`${c.id}:${treeVersion[c.id] ?? 0}`} profile={c} onMenu={openMenu} query={query} />
        ))}
      </div>
      {menu?.object && (
        <>
          <button className="mback" aria-label={t("Close menu")} onClick={() => setMenu(null)} />
          <ObjectMenu object={menu.object} top={menu.top} item={item} />
        </>
      )}
      {menu && !menu.object && (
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
      <button className="btn" onClick={() => show({ name: "form", id: null })}>
        {t("New connection")}
      </button>
    </aside>
  );
}

function ObjectMenu({ object, top, item }: { object: DbObject; top: number; item(label: string, action: () => void, className?: string): React.ReactNode }) {
  const t = useT();
  const relation = object.kind === "table" || object.kind === "view" || object.kind === "matview";
  return (
    <div className="cmenu" role="menu" aria-label={t("Object options")} style={{ top }}>
      {relation && item("View data", () => void openObject(object, "data"))}
      {object.kind === "table" && item("View columns", () => void openObject(object, "columns"))}
      {item("View definition", () => void openObject(object, "definition"))}
      {item("New query", () => void newQueryFor(object))}
      {item("Copy name", () => void copyName(object))}
      {object.kind === "table" ? (
        item("Export SQL dump…", () => void exportDumpOf(object))
      ) : (
        <button role="menuitem" disabled title={t("Only tables can be exported")}>{t("Export SQL dump…")}</button>
      )}
      {item("Drop…", () => void askDrop(object), "bad")}
    </div>
  );
}

function Server({ profile, onMenu, query }: { profile: Profile; onMenu: OpenMenu; query: string }) {
  const t = useT();
  const active = useApp((s) => s.activeId === profile.id);
  const connected = useApp((s) => !!s.connected[profile.id]);
  const open = useApp((s) => s.open);
  // Until it is opened or closed here, only the current connection is open.
  const [expanded, setExpanded] = useOpen(profile.id, nodeKey(server), active);
  // What was loaded, by node, which is all a filter can search.
  const [cache] = useState<Cache>(() => new Map());
  const root = nodeKey(server);
  const named = !!query && profile.name.toLowerCase().includes(query);
  const found = !!query && !named && connected && matches(cache, root, query);
  const shown = connected && (expanded || found);
  const connect = () => { setExpanded(true); void open(profile.id); };
  if (query && !named && !found) return null;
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
      {shown && <Children connectionId={profile.id} parent={server} depth={1} cache={cache} query={named ? "" : query} onMenu={onMenu} />}
    </>
  );
}

/** Whether a node is open, remembered between runs. */
function useOpen(connectionId: string, key: string, fallback = false) {
  const open = useTreeMemory((s) => s.open[connectionId]?.[key] ?? fallback);
  const setOpen = useTreeMemory((s) => s.setOpen);
  return [open, (value: boolean) => setOpen(connectionId, key, value)] as const;
}

interface Level {
  connectionId: string;
  depth: number;
  cache: Cache;
  /** The filter, empty below a node that matches it. */
  query: string;
  onMenu: OpenMenu;
  /** The table above, whose columns the leaves below may be. */
  table?: TreeNode["node"];
}

/** Loads one level each time it is shown. */
function Children({ parent, ...level }: Level & { parent: TreeNode["node"] }) {
  const t = useT();
  const { connectionId, cache, depth } = level;
  const key = nodeKey(parent);
  const [nodes, setNodes] = useState<TreeNode[] | { error: DbError } | null>(() => cache.get(key) ?? null);
  useEffect(() => {
    api.treeChildren(connectionId, parent).then(
      (loaded) => { cache.set(key, loaded); setNodes(loaded); },
      (e) => setNodes({ error: toDbError(e) }),
    );
  }, [connectionId, parent, cache, key]);
  const pad = { paddingLeft: depth * 12 + 16 };
  if (nodes === null) return <div className="node" style={pad}><span className="note">…</span></div>;
  if ("error" in nodes) {
    const message = errorMessage(t, nodes.error);
    return <div className="node" style={pad} title={message}><span className="note">{message}</span></div>;
  }
  return nodes.map((n) => <Item key={`${n.node.kind}:${n.label}`} item={n} {...level} />);
}

function Item({ item, ...level }: Level & { item: TreeNode }) {
  const t = useT();
  const { connectionId, depth, cache, query, onMenu } = level;
  const key = nodeKey(item.node);
  const [open, setExpanded] = useOpen(connectionId, key);
  // Folders are not objects, so their names do not match.
  const self = !!query && !item.dir && item.label.toLowerCase().includes(query);
  const found = !!query && !self && item.expandable && matches(cache, key, query);
  const expanded = item.expandable && (open || found);
  const toggle = () => item.expandable && setExpanded(!expanded);
  const openTable = useApp((s) => s.openTable);
  const { kind, database, schema, name } = item.node;
  const engine = useApp((s) => engineOf(s.connections.find((c) => c.id === connectionId)));
  const object: DbObject | null = !item.dir && isObjectKind(kind) && worksWith(engine, "objects")
    ? { connectionId, database: database!, schema: schema!, kind, name: name! }
    : null;
  // A column opens its table.
  const column = (item.icon === "column" || item.icon === "key") && level.table && worksWith(engine, "objects")
    ? { connectionId, database: level.table.database!, schema: level.table.schema!, kind: "table" as const, name: level.table.name! }
    : null;
  // Without object tabs, a table opens in the table editor; elsewhere only in the tree.
  const table = !object && worksWith(engine, "table") && !item.dir && kind === "table"
    ? { connectionId, database: database!, schema: schema!, name: name! }
    : null;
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
  // The folder of users, and each one in it, open the users screen.
  const role = (kind === "roles" || kind === "logins" || item.icon === "role") && worksWith(engine, "users")
    ? usersView(engine.id, item)
    : null;
  const pick = () => {
    if (role) void openUsers(connectionId, role);
    else if (object) void openObject(object);
    else if (column) void openObject(column, "columns");
    else if (table) void openTable(table);
    else if (keys) void openKeys(connectionId, database, kind === "key" ? { key: name } : { prefix: name });
    else if (collection) openCollection();
    else toggle();
  };
  const shown = useApp(
    (s) => !!table && s.screen.name === "table" && tableKey(s.screen.table) === tableKey(table),
  );
  const current = useObjects((s) => !!object && s.activeId === objectId(object));
  const onScreen = useApp((s) => s.screen.name === "workspace");
  const label = item.dir ? t(item.label) : item.label;
  if (query && !self && !found) return null;
  return (
    <>
      <div className={`node ${shown || selected || (current && onScreen) ? "on" : ""}`} style={{ paddingInlineStart: depth * 12 }} onContextMenu={object ? (e) => onMenu(connectionId, e, object) : undefined}>
        <button className="tw" tabIndex={item.expandable ? 0 : -1} aria-expanded={item.expandable ? expanded : undefined} aria-label={label} onClick={toggle}>
          {item.expandable ? (expanded ? "▾" : "▸") : ""}
        </button>
        <button className="label" onClick={pick} title={label}>
          <span className={`ic i-${item.icon} ${item.dir ? "dir" : ""}`} aria-hidden="true" />
          <span className="nm">{label}</span>
        </button>
        {object && <button className="more" aria-label={t("Options for {0}", label)} title={t("Object options")} onClick={(e) => onMenu(connectionId, e, object)}>⋯</button>}
      </div>
      {expanded && <Children {...level} parent={item.node} depth={depth + 1} query={self ? "" : query} table={kind === "table" && !item.dir ? item.node : level.table} />}
    </>
  );
}
