import { useEffect } from "react";
import { clockTime } from "../../app/dates";
import { engineOf, worksWith } from "../../app/engines";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import type { StatementStats } from "../../ipc";
import { useDocuments } from "../documents/store";
import { parseFind } from "../documents/find";
import { DocumentProfiler } from "./DocumentProfiler";
import { Failure, Waiting } from "../results/ResultsPanel";
import { CHART_MINUTES, SLOW_MS, explainable, formatMs, lastMinute, meanMs, minuteMeans, runnable, since, slowCount, slowMinutes, slowest } from "./profiler";
import { POLL_MS, useProfiler } from "./store";
import { SlowLogScreen } from "./SlowLog";
import { errorMessage } from "../../app/errors";

const PRELOAD = "shared_preload_libraries = 'pg_stat_statements'";
const CREATE = "CREATE EXTENSION pg_stat_statements;";

const SCHEMA_ON = "[mysqld]\nperformance_schema = ON";
const CONSUMERS_ON =
  "UPDATE performance_schema.setup_consumers SET enabled = 'YES'\nWHERE name IN ('global_instrumentation', 'statements_digest');";
const grant = (user: string) =>
  `GRANT SELECT ON performance_schema.events_statements_summary_by_digest TO '${user.replace(/\\/g, "\\\\").replace(/'/g, "''")}'@'%';`;

const serverState = (user: string) => {
  const login = `[${user.replace(/]/g, "]]")}]`;
  return `-- SQL Server 2022 and later\nGRANT VIEW SERVER PERFORMANCE STATE TO ${login};\n-- SQL Server 2019 and earlier\nGRANT VIEW SERVER STATE TO ${login};`;
};

/** The grants a user needs, with the name written as Oracle reads it. */
const oracleGrants = (user: string) => {
  const login = /^[A-Za-z][A-Za-z0-9_$#]*$/.test(user) ? user : `"${user.replace(/"/g, "")}"`;
  return ["v_$sqlarea", "v_$session", "v_$parameter"].map((view) => `GRANT SELECT ON sys.${view} TO ${login};`).join("\n");
};

export function ProfilerScreen() {
  const t = useT();
  const active = useActive();
  const database = useDatabaseName();
  const { connected, connecting, open } = useApp();
  const isConnected = !!(active && connected[active.id]);

  if (!active || !isConnected) {
    return (
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          {connecting && connecting === active?.id ? (
            <Waiting label={t("Connecting…")} />
          ) : (
            <div className="state">
              {active && <button className="btn pri" onClick={() => void open(active.id)}>{t("Connect")}</button>}
              <span className="mu">{t("Not connected")}</span>
            </div>
          )}
        </section>
      </main>
    );
  }
  if (engineOf(active).documents) return <DocumentProfiler id={active.id} />;
  // Redis keeps no statement statistics: its profiler is the slow log.
  if (engineOf(active).keyValue) return <SlowLogScreen key={active.id} id={active.id} />;
  return <Profile id={active.id} target={`${active.id}/${active.host}:${active.port}/${database}`} />;
}

function Profile({ id, target }: { id: string; target: string }) {
  const t = useT();
  const { target: watched, snapshot, error, paused, watch, poll } = useProfiler();
  const engine = engineOf(useActive()).id;

  useEffect(() => watch(target), [target, watch]);
  useEffect(() => {
    if (paused || watched !== target) return;
    let timer: ReturnType<typeof setTimeout>;
    let stopped = false;
    // The next snapshot is asked for only once this one arrived.
    const tick = async () => {
      await poll(id);
      if (!stopped) timer = setTimeout(tick, POLL_MS);
    };
    void tick();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [id, target, watched, paused, poll]);

  if (watched !== target || !snapshot) {
    return (
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          {error ? <Failure error={error} /> : <Waiting label={t("Reading statistics…")} />}
        </section>
      </main>
    );
  }
  if (snapshot.status === "notInstalled" || snapshot.status === "notLoaded") {
    return <Unavailable installed={snapshot.status === "notLoaded"} id={id} />;
  }
  if (snapshot.status === "noPrivilege" && engine === "sqlserver") return <NoServerState id={id} />;
  if (snapshot.status === "noPrivilege" && engine === "oracle") return <NoViews id={id} />;
  if (snapshot.status !== "ready" && snapshot.status !== "profilerOff") return <NoDigests reason={snapshot.status} id={id} />;

  return (
    <main className="main">
      {error && <div className="err" role="alert">{errorMessage(t, error)}</div>}
      <Cards />
      <Chart id={id} />
      <Slowest />
    </main>
  );
}

/** What to do on a server that gathers no statistics. */
function Unavailable({ installed, id }: { installed: boolean; id: string }) {
  const t = useT();
  const { copyToEditor } = useApp();
  const poll = useProfiler((s) => s.poll);
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="state">
          <b>{t("The profiler needs pg_stat_statements")}</b>
          <span>{t(installed ? "The extension is installed, but the server did not load it." : "This database does not have the extension.")}</span>
          <span className="mu">{t("Add this to postgresql.conf, keeping any library already listed, and restart the server:")}</span>
          <pre className="mono" style={{ margin: 0 }}>{PRELOAD}</pre>
          {!installed && (
            <>
              <span className="mu">{t("Then run this in the database, with a role allowed to create extensions:")}</span>
              <pre className="mono" style={{ margin: 0 }}>{CREATE}</pre>
            </>
          )}
          <div style={{ display: "flex", gap: 8 }}>
            {!installed && <button className="btn" onClick={() => copyToEditor(CREATE)}>{t("Copy to editor")}</button>}
            <button className="btn pri" onClick={() => void poll(id)}>{t("Check again")}</button>
          </div>
        </div>
      </section>
    </main>
  );
}

/** What to do on a MySQL server whose statement digests cannot be read. */
function NoDigests({ reason, id }: { reason: "performanceSchemaOff" | "digestsOff" | "noPrivilege"; id: string }) {
  const t = useT();
  const { copyToEditor } = useApp();
  const user = useActive()?.user ?? "";
  const poll = useProfiler((s) => s.poll);
  const [problem, remedy, code] = {
    performanceSchemaOff: ["performance_schema is turned off on this server.", "Add this to the server's configuration file and restart the server:", SCHEMA_ON],
    digestsOff: ["The server is not collecting statement digests.", "Run this with a user allowed to change the Performance Schema settings:", CONSUMERS_ON],
    noPrivilege: ["Your user is not allowed to read the statement digests.", "Ask an administrator to run this, with the host of your account:", grant(user)],
  }[reason];
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="state">
          <b>{t("The profiler needs the statement digests of performance_schema")}</b>
          <span>{t(problem)}</span>
          <span className="mu">{t(remedy)}</span>
          <pre className="mono" style={{ margin: 0 }}>{code}</pre>
          <div style={{ display: "flex", gap: 8 }}>
            {reason !== "performanceSchemaOff" && <button className="btn" onClick={() => copyToEditor(code)}>{t("Copy to editor")}</button>}
            <button className="btn pri" onClick={() => void poll(id)}>{t("Check again")}</button>
          </div>
        </div>
      </section>
    </main>
  );
}

/** What to do when a SQL Server login may not read the server's statistics. */
function NoServerState({ id }: { id: string }) {
  const t = useT();
  const { copyToEditor } = useApp();
  const user = useActive()?.user ?? "";
  const poll = useProfiler((s) => s.poll);
  const code = serverState(user);
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="state">
          <b>{t("The profiler needs permission to read the server's statistics")}</b>
          <span>{t("Your user is not allowed to read the statistics of cached queries.")}</span>
          <span className="mu">{t("Ask an administrator to run this in the master database. Azure SQL Database needs VIEW DATABASE STATE in the database instead.")}</span>
          <pre className="mono" style={{ margin: 0 }}>{code}</pre>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn" onClick={() => copyToEditor(code)}>{t("Copy to editor")}</button>
            <button className="btn pri" onClick={() => void poll(id)}>{t("Check again")}</button>
          </div>
        </div>
      </section>
    </main>
  );
}

/** What to do when an Oracle user may not read the dynamic views. */
function NoViews({ id }: { id: string }) {
  const t = useT();
  const { copyToEditor } = useApp();
  const user = useActive()?.user ?? "";
  const poll = useProfiler((s) => s.poll);
  const code = oracleGrants(user);
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="state">
          <b>{t("The profiler needs permission to read the server's statistics")}</b>
          <span>{t("Your user is not allowed to read the server's dynamic performance views.")}</span>
          <span className="mu">{t("Ask an administrator to run this, signed in as SYS:")}</span>
          <pre className="mono" style={{ margin: 0 }}>{code}</pre>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn" onClick={() => copyToEditor(code)}>{t("Copy to editor")}</button>
            <button className="btn pri" onClick={() => void poll(id)}>{t("Check again")}</button>
          </div>
        </div>
      </section>
    </main>
  );
}

function Card({ label, value, note, bad }: { label: string; value: string | number; note: string; bad?: boolean }) {
  return (
    <div className="stat">
      <span className="mu">{label}</span>
      <b style={bad ? { color: "var(--danger)" } : undefined}>{value}</b>
      <span className="mu">{note}</span>
    </div>
  );
}

export function Cards() {
  const t = useT();
  const { snapshot, samples, paused } = useProfiler();
  const engine = engineOf(useActive()).id;
  const cached = engine === "sqlserver" ? "by mean, of cached plans" : engine === "oracle" ? "by mean, of cached statements" : engine === "mongodb" ? "by mean, of profiled operations" : "by mean, since reset";
  if (snapshot?.status !== "ready") return null;
  const recent = lastMinute(samples, Date.now());
  const window = t(paused ? "paused" : recent ? "last minute" : "measuring…");
  const slow = slowCount(snapshot.statements);
  return (
    <div style={{ display: "flex", gap: 10 }}>
      <Card label={t("Queries / min")} value={recent?.perMinute ?? "—"} note={window} />
      <Card label={t("Mean latency")} value={recent?.meanMs != null ? formatMs(recent.meanMs) : "—"} note={window} />
      <Card label={t("Slow queries (> 40 ms)")} value={slow} bad={slow > 0} note={t(cached)} />
      <Card label={t("Connections")} value={`${snapshot.connections} / ${snapshot.maxConnections}`} note={t("whole server")} />
    </div>
  );
}

export function Chart({ id }: { id: string }) {
  const t = useT();
  const { samples, paused, recording, setPaused, record, stop } = useProfiler();
  const means = minuteMeans(samples, Date.now());
  const peak = Math.max(0, ...means.map((ms) => ms ?? 0));
  const isRecording = !!recording && !recording.end;
  const slow = slowMinutes(means).map((ago) => (ago ? t("{0} min ago", ago) : t("now"))).join(", ");
  const description = !peak
    ? t("No latency measured yet")
    : slow
      ? t("Mean latency per minute, peaking at {0}. Above 40 ms: {1}", formatMs(peak), slow)
      : t("Mean latency per minute, peaking at {0}. No minute above 40 ms", formatMs(peak));
  return (
    <section className="panel" style={{ flex: "none" }}>
      <div className="bar">
        <b>{t("Mean latency, last 24 minutes")}</b>
        <span className="mu">{t("red is above 40 ms · measured while the profiler is open")}</span>
        <button className="btn sp" onClick={() => setPaused(!paused)}>{t(paused ? "Resume" : "Pause")}</button>
        <button className="btn pri" onClick={() => void (isRecording ? stop(id) : record(id))}>
          {t(isRecording ? "Stop recording" : "Record session")}
        </button>
      </div>
      <div
        role="img"
        aria-label={description}
        style={{ display: "flex", alignItems: "flex-end", gap: 6, height: 160, padding: "12px 16px 0" }}
      >
        {means.every((ms) => ms === null) && (
          <span className="mu" style={{ alignSelf: "center", margin: "0 auto" }}>
            {t(paused ? "Paused. Resume to measure." : "Measuring. The first points appear in a few seconds.")}
          </span>
        )}
        {means.map((ms, i) => (
          <div
            key={i}
            className="latency"
            title={ms === null ? undefined : formatMs(ms)}
            style={{
              flex: 1,
              height: ms === null ? 0 : Math.max(2, (ms / peak) * 128),
              borderRadius: "3px 3px 0 0",
              background: `var(${ms !== null && ms > SLOW_MS ? "--danger" : "--accent"})`,
            }}
          />
        ))}
      </div>
      <div className="mu" style={{ display: "flex", justifyContent: "space-between", padding: "6px 16px 10px", fontSize: 11 }}>
        <span>{t("{0} min ago", CHART_MINUTES)}</span>
        <span>{t("now")}</span>
      </div>
    </section>
  );
}

export function Slowest() {
  const t = useT();
  const { snapshot, previous, recording, discard } = useProfiler();
  const language = useApp((s) => s.language);
  const engine = engineOf(useActive()).id;
  if (snapshot?.status !== "ready") return null;
  const end = recording ? (recording.end ?? previous) : null;
  const statements = recording
    ? since(recording.start.data.statements, (end ?? recording.start).data.statements)
    : snapshot.statements;
  const time = (at: number) => clockTime(at, language);
  const note = !recording
    ? t(engine === "sqlserver" ? "of the plans still in the server's cache" : engine === "oracle" ? "of the statements still in the shared pool" : engine === "mongodb" ? "of the operations still in system.profile" : "since the server's statistics were reset")
    : recording.end
      ? t("recorded from {0} to {1}", time(recording.start.at), time(recording.end.at))
      : t("recording since {0}", time(recording.start.at));
  return (
    <section className="panel" style={{ flex: 1 }}>
      <div className="bar">
        <b>{t("Slowest queries")}</b>
        <span className="mu">{note}</span>
        {recording?.end && <button className="btn sp" onClick={discard}>{t("Discard recording")}</button>}
      </div>
      {snapshot.hidden > 0 && (
        <div className="mu" style={{ padding: "6px 12px" }}>
          {t("Statements of other users are hidden: {0}. Reading them needs the pg_read_all_stats role.", snapshot.hidden)}
        </div>
      )}
      {statements.length === 0 ? (
        <div className="state"><span className="mu">{t("No queries yet")}</span></div>
      ) : (
        // The highest time of one run cannot be told for a period, only since the reset.
        <StatementTable statements={slowest(statements)} withMax={!recording && engine !== "oracle"} />
      )}
    </section>
  );
}

function StatementTable({ statements, withMax }: { statements: StatementStats[]; withMax: boolean }) {
  const t = useT();
  return (
    <div className="history">
      <table>
        <thead>
          <tr>
            <th>{t("query")}</th>
            <th>{t("calls")}</th>
            <th>{t("mean")}</th>
            {withMax && <th>{t("max")}</th>}
            <th>{t("rows")}</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {statements.map((s) => (
            <tr key={s.id}>
              <td className="query" title={s.query.slice(0, 300)}>{s.query.slice(0, 300)}</td>
              <td>{s.calls}</td>
              <td>{formatMs(meanMs(s))}</td>
              {withMax && <td>{formatMs(s.maxMs)}</td>}
              <td>{s.rows}</td>
              <td><ExplainLink query={s.query} /></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const placeholders: Partial<Record<string, string>> = {
  mysql: "Replace ? and ... with values, then explain.",
  sqlserver: "Replace the @ parameters with values, then explain.",
  oracle: "Replace the bind variables with values, then explain.",
};

/** Opens the planner on a new tab holding the statement. Nothing runs. */
function ExplainLink({ query }: { query: string }) {
  const t = useT();
  const engine = engineOf(useActive());
  const kind = explainable(query, engine.id);
  if (!kind || !worksWith(engine, "plan")) return null;
  const explain = () => {
    const app = useApp.getState();
    const find = engine.documents && parseFind(query);
    if (find) {
      useDocuments.getState().select({ connectionId: app.activeId!, database: find.database, name: find.name, view: false, query: find.query, pending: true });
      app.show({ name: "plan" });
      return;
    }
    app.copyToEditor(runnable(query, engine.id));
    if (kind === "ready") app.show({ name: "plan" });
    else app.notify(placeholders[engine.id] ?? "Replace $1, $2… with values, then explain.");
  };
  return <button className="link" onClick={explain}>{t("Explain")}</button>;
}
