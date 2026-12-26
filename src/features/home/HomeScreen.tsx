import { UpdateButton } from "../update/UpdateButton";
import { useEffect, type ReactNode } from "react";
import { shortDate } from "../../app/dates";
import { modKey } from "../../app/platform";
import { useApp, useT } from "../../app/store";
import { mascot } from "../../theme";
import { fileSize, useBackup, when } from "../backup/backup";
import { formatMs, meanMs } from "../profiler/profiler";
import { useProfiler } from "../profiler/store";
import { useSaved } from "../saved/saved";
import { formatLastUsed, lastVerified, recentConnections, recentQueries, slowQueries, staleBackups } from "./home";
import { readLastUsed } from "./lastUsed";
import { Art } from "../../theme/Art";
import { cassandraHost, engineOf } from "../../app/engines";

const environments = { development: "Development", staging: "Staging", production: "Production" };

/** Showing it only reads local files; connecting waits for a click. */
export function HomeScreen() {
  const t = useT();
  const { theme, show, setSearching } = useApp();

  return (
    <main className="home">
      <div className="home-body">
        <header style={{ display: "flex", alignItems: "center", gap: 20, flexWrap: "wrap" }}>
          <Art svg={mascot(theme)} height={88} />
          <div>
            <h1 style={{ margin: 0, fontSize: 40, lineHeight: "44px", letterSpacing: "-.02em" }}>Teiú Studio</h1>
            <div style={{ color: "var(--accent)", fontSize: 15, fontWeight: 700 }}>{t("connect · query · manage")}</div>
          </div>
          <button className="btn pri sp" style={{ height: 40 }} onClick={() => show({ name: "form", id: null })}>
            {t("New connection")}
          </button>
          <UpdateButton />
        </header>
        <button className="find home-find" onClick={() => setSearching(true)}>
          {t("Search connections, tables, saved queries and commands")}
          <span className="mono sp">{modKey}K</span>
        </button>
        <RecentConnections />
        <div style={{ display: "flex", gap: 12, flexWrap: "wrap", alignItems: "stretch" }}>
          <RecentQueries />
          <Attention />
        </div>
      </div>
    </main>
  );
}

function RecentConnections() {
  const t = useT();
  const { connections, language, open } = useApp();
  const lastUsed = readLastUsed();
  const now = Date.now();

  return (
    <section aria-label={t("Recent connections")}>
      <div className="cap">{t("Recent connections")}</div>
      <div className="home-cards">
        {recentConnections(connections, lastUsed).map((c) => (
          <button key={c.id} className="home-card" onClick={() => void open(c.id)}>
            <span style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span className={`ic srv db-${engineOf(c).badge}`} aria-hidden="true" />
              <b style={{ fontSize: 16 }}>{c.name}</b>
            </span>
            <span className="mu">{engineOf(c).name} · {engineOf(c).id === "cassandra" ? cassandraHost(c.host)[0] : c.host}</span>
            <span style={{ display: "flex", alignItems: "center", gap: 8, marginTop: "auto" }}>
              <span className={`chip ${c.environment === "production" ? "bad" : ""}`}>{t(environments[c.environment])}</span>
              {lastUsed[c.id] && <span className="mu sp">{formatLastUsed(lastUsed[c.id], now, language, t)}</span>}
            </span>
          </button>
        ))}
      </div>
    </section>
  );
}

function RecentQueries() {
  const t = useT();
  const { connections, show, openSaved } = useApp();
  const library = useSaved();
  if (!library?.queries.length) return null;

  return (
    <section className="panel" style={{ flex: "1 1 460px" }} aria-label={t("Pick up where you left off")}>
      <div className="bar">
        <b>{t("Pick up where you left off")}</b>
        <button className="link sp" onClick={() => show({ name: "history" })}>{t("History")}</button>
        <button className="link" onClick={() => show({ name: "saved" })}>{t("All saved")}</button>
      </div>
      {recentQueries(library.queries).map((q) => (
        <button key={q.id} className="home-row" onClick={() => void openSaved(q)}>
          <span style={{ minWidth: 0, flex: 1 }}>
            <b>{q.name}</b>
            <span className="mono mu home-line">{q.sql.replace(/\s+/g, " ")}</span>
          </span>
          <span className="mu">{connections.find((c) => c.id === q.connectionId)?.name ?? q.connectionName}</span>
        </button>
      ))}
    </section>
  );
}

function Item({ color, title, detail, action, onAction }: { color: string; title: string; detail: ReactNode; action: string; onAction(): void }) {
  return (
    <div className="home-row">
      <span aria-hidden="true" style={{ width: 8, height: 8, borderRadius: 99, flex: "none", background: `var(${color})` }} />
      <span style={{ minWidth: 0, flex: 1 }}>
        <b>{title}</b>
        <span className="mu home-line">{detail}</span>
      </span>
      <button className="btn" onClick={onAction}>{action}</button>
    </div>
  );
}

function Attention() {
  const t = useT();
  const { connections, language, open, openOn, show } = useApp();
  const backups = useBackup((s) => s.backups);
  const { target, snapshot } = useProfiler();
  useEffect(() => void useBackup.getState().load(), []);

  const slow = slowQueries(target, snapshot, connections);
  const stale = staleBackups(backups, connections, Date.now());
  const verified = lastVerified(backups, connections);
  if (!slow && !stale.length && !verified) return null;

  const name = (id: string) => connections.find((c) => c.id === id)!.name;
  const profile = async (connectionId: string, database: string) => {
    if (await openOn(connectionId, database)) show({ name: "profiler" });
  };
  const backUp = async (connectionId: string, database: string) => {
    if (await openOn(connectionId, database)) show({ name: "backup" });
  };
  // The list of backups belongs to the connection, whatever database it is on.
  const openBackups = async (connectionId: string) => {
    await open(connectionId);
    if (useApp.getState().activeId === connectionId && useApp.getState().connected[connectionId]) show({ name: "backup" });
  };

  return (
    <section className="panel" style={{ flex: "1 1 420px" }} aria-label={t("Needs attention")}>
      <div className="bar"><b>{t("Needs attention")}</b></div>
      {slow && (
        <Item
          color="--danger"
          title={t(slow.count === 1 ? "1 slow query on {0}" : "{1} slow queries on {0}", name(slow.connectionId), slow.count)}
          detail={t("Slowest: {0}, {1}", slow.slowest.query.replace(/\s+/g, " ").slice(0, 60), formatMs(meanMs(slow.slowest)))}
          action={t("Profile")}
          onAction={() => void profile(slow.connectionId, slow.database)}
        />
      )}
      {stale.map((b) => (
        <Item
          key={b.id}
          color="--string"
          title={t("{0} was last backed up on {1}", b.database, shortDate(b.createdAt, language))}
          detail={`${name(b.connectionId)} · ${t("No backup in the past 3 days")}`}
          action={t("Back up")}
          onAction={() => void backUp(b.connectionId, b.database)}
        />
      ))}
      {verified && (
        <Item
          color="--accent"
          title={t(engineOf(connections.find((c) => c.id === verified.connectionId)).id === "mysql" ? "{0} backup saved and read back" : "{0} backup verified", verified.database)}
          detail={[name(verified.connectionId), when(language, verified.createdAt), verified.size !== null && fileSize(verified.size)].filter(Boolean).join(" · ")}
          action={t("Open")}
          onAction={() => void openBackups(verified.connectionId)}
        />
      )}
    </section>
  );
}
