import { mascot } from "../theme";
import { DatabaseSelect } from "./DatabaseSelect";
import { Icon } from "./icons";
import { modKey } from "./platform";
import { screens } from "./screens";
import { engineOf, worksWith } from "./engines";
import { missingFeature, serverWarning } from "./server";
import { useActive, useApp, useT, type ToolName } from "./store";
import { version } from "../../package.json";
import { Art } from "../theme/Art";
import { UpdateButton } from "../features/update/UpdateButton";

const environments = { development: "Development", staging: "Staging", production: "Production" };

export function TopBar() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const active = useActive();
  const warning = serverWarning(useApp((s) => (active ? s.servers[active.id] : undefined)));
  const setSearching = useApp((s) => s.setSearching);
  const show = useApp((s) => s.show);
  return (
    <div className="top">
      <button className="home-link" title={t("Home")} aria-label={t("Home")} onClick={() => show({ name: "home" })}>
        <Art svg={mascot(theme)} height={30} />
        <b style={{ fontSize: 19 }}>Teiú Studio</b>
      </button>
      {active && (
        <>
          <span className="mu">/</span>
          <span>{engineOf(active).name} · {active.name}</span>
          {/* A document database's collections are all in the tree; its profile names the one that signs in. */}
          {!engineOf(active).documents && (
            <>
              <span className="mu">/</span>
              <DatabaseSelect key={active.id} connectionId={active.id} />
            </>
          )}
          <span className={`chip ${active.environment === "production" ? "bad" : ""}`}>{t(environments[active.environment])}</span>
          {active.readOnly && <span className="chip">{t("Read-only connection")}</span>}
          {warning && <span className="chip bad" title={t(...warning)}>{t("Unsupported server")}</span>}
        </>
      )}
      <button className="sp find" title={`${t("Command search")} (${modKey}K)`} onClick={() => setSearching(true)} style={{ width: 300, height: 30, border: "1px solid var(--border)", borderRadius: 8, background: "var(--bg)", display: "flex", alignItems: "center", gap: 8, padding: "0 10px", color: "var(--muted)" }}>
        <Icon name="search" size={14} />
        {t("Search tables, queries, commands")}
      </button>
      <UpdateButton />
    </div>
  );
}

const tools = [
  ["terminal", "workspace", "SQL workspace"], ["bookmark", "saved", "Saved queries"], ["history", "history", "History"],
  ["plan", "plan", "Query planner"], ["profiler", "profiler", "Profiler"], ["diagram", "diagram", "ER diagram"],
  ["transfer", "transfer", "Import and export"], ["backup", "backup", "Backup and restore"],
  ["plug", "mcp", "AI access (MCP)"], ["settings", "settings", "Settings and themes"],
] as const;

export function Rail() {
  const t = useT();
  const show = useApp((s) => s.show);
  const current = useApp((s) => (s.screen.name === "table" ? "workspace" : s.screen.name));
  const active = useActive();
  const engine = engineOf(active);
  const server = useApp((s) => (active ? s.servers[active.id] : undefined));
  const unavailable = (name: ToolName) => {
    if (!screens[name]) return t("Not available yet");
    if (worksWith(engine, name)) return (name === "plan" || name === "backup" || name === "profiler" ? missingFeature(t, server, name) : null) ?? null;
    // Data Pump and RMAN write on the server's disk, out of the app's reach.
    if (engine.id === "oracle" && name === "backup") return t("Oracle backups are made on the server, with Data Pump or RMAN");
    return t("Not available for {0} yet", engine.name);
  };
  return (
    <nav className="rail" aria-label={t("Tools")}>
      {tools.map(([icon, name, label]) => (
        <button
          key={name}
          aria-label={t(label)}
          title={unavailable(name) ? `${t(label)} — ${unavailable(name)}` : t(label)}
          aria-current={current === name ? "page" : undefined}
          disabled={!!unavailable(name)}
          onClick={() => {
            // Redis's console is left for its keys by the workspace's own button.
            if (name === "workspace") useApp.getState().showKeyConsole(false);
            show({ name });
          }}
          style={name === "settings" ? { marginTop: "auto" } : undefined}
        >
          <Icon name={icon} />
        </button>
      ))}
    </nav>
  );
}

export function StatusBar() {
  const t = useT();
  const { activeId, connected, connecting, writable } = useApp();
  const active = useActive();
  const open = !!activeId && !!connected[activeId];
  // Production stays read-only until writing is enabled for the session.
  const readOnly = !!active && (active.readOnly || (active.environment === "production" && !writable[active.id]));
  const server = useApp((s) => (activeId ? s.servers[activeId] : undefined));
  const session = missingFeature(t, server, "readOnlySession");
  const status = open ? `● ${t("Connected")}` : connecting ? t("Connecting…") : t("Not connected");
  return (
    <div className="status">
      <span>{status}</span>
      {open && <span title={readOnly && session ? `${t("The server cannot enforce a read-only session: reads run in read-only transactions.")} ${session}` : undefined}>{t(readOnly ? "Read-only" : "Read and write")}</span>}
      {open && server && <span>{server.name}</span>}
      <span className="sp">UTF-8</span>
      <span>Teiú Studio {version}</span>
    </div>
  );
}
