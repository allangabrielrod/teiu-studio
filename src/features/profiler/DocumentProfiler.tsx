/** The profiler of a MongoDB database: its level, and what `system.profile` holds. */
import { useEffect, useState } from "react";
import { errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useActive, useApp, useT } from "../../app/store";
import { api, toDbError, type DbError } from "../../ipc";
import { useDocuments } from "../documents/store";
import { Failure, Waiting } from "../results/ResultsPanel";
import { Cards, Chart, Slowest } from "./ProfilerScreen";
import { POLL_MS, useProfiler } from "./store";

const levels = ["Off", "Slow operations", "All operations"];

export function DocumentProfiler({ id }: { id: string }) {
  const t = useT();
  const active = useActive()!;
  const version = useApp((s) => s.treeVersion[id] ?? 0);
  const [databases, setDatabases] = useState<string[]>([]);
  const [picked, setPicked] = useState<string | null>(null);
  const selected = useDocuments((s) => (s.selected?.connectionId === id ? s.selected.database : null));
  const wanted = picked ?? selected;
  const database = wanted && databases.includes(wanted) ? wanted : databases[0];

  useEffect(() => {
    api.treeChildren(id, { kind: "databases" }).then(
      (nodes) => setDatabases(nodes.map((n) => n.label).filter((name) => !["admin", "config", "local"].includes(name))),
      (error) => useApp.getState().notifyError(error),
    );
  }, [id, version]);

  if (!database) {
    return (
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          <div className="state"><span className="mu">{t("No database to profile")}</span></div>
        </section>
      </main>
    );
  }
  return (
    <Database key={database} id={id} database={database} target={`${id}/${active.host}:${active.port}/${database}`}>
      <select aria-label={t("Database")} value={database} onChange={(e) => setPicked(e.target.value)}>
        {databases.map((name) => <option key={name} value={name}>{name}</option>)}
      </select>
    </Database>
  );
}

function Database({ id, database, target, children }: { id: string; database: string; target: string; children: React.ReactNode }) {
  const t = useT();
  const active = useActive()!;
  const writable = useApp((s) => !!s.writable[id]);
  const { target: watched, snapshot, error, paused, watch, poll } = useProfiler();
  const [level, setLevel] = useState<number | null>(null);
  const [asking, setAsking] = useState<number | null>(null);
  const [failure, setFailure] = useState<DbError | null>(null);
  const production = active.environment === "production";
  const canWrite = !active.readOnly && (!production || writable);
  const locked = active.readOnly ? "This connection is read-only" : "Read-only until you enable writing.";

  useEffect(() => watch(target, database), [target, database, watch]);
  useEffect(() => {
    api.profilingLevel(id, database).then(setLevel, (e) => setFailure(toDbError(e)));
  }, [id, database]);
  useEffect(() => {
    if (paused || watched !== target) return;
    let timer: ReturnType<typeof setTimeout>;
    let stopped = false;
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

  const set = async (next: number) => {
    setAsking(null);
    setFailure(null);
    try {
      await api.setProfilingLevel(id, database, next, true);
      setLevel(next);
      await poll(id);
    } catch (e) {
      setFailure(toDbError(e));
    }
  };
  const ready = watched === target && snapshot?.status === "ready";

  return (
    <main className="main">
      <section className="panel" style={{ flex: "none" }}>
        <div className="bar">
          <b>{t("Profiler level")}</b>
          {children}
          <span className="mu">{level === null ? "…" : t(levels[level])}</span>
          {!canWrite && <span className="mu sp">{t(locked)}</span>}
          {[1, 2, 0].map((next, i) => (
            <button key={next} className={`btn ${canWrite && i === 0 ? "sp" : ""}`} disabled={!canWrite || level === next} onClick={() => setAsking(next)}>
              {t(["Profile slow operations", "Profile all operations", "Turn off"][i])}
            </button>
          ))}
          {production && !active.readOnly && (
            <button className="btn" onClick={() => void useApp.getState().setWritable(!writable)}>{t(writable ? "Back to read-only" : "Enable writing")}</button>
          )}
        </div>
        {failure && <div className="err" role="alert">{errorMessage(t, failure)}</div>}
      </section>
      {ready ? (
        <>
          {error && <div className="err" role="alert">{errorMessage(t, error)}</div>}
          <Cards />
          <Chart id={id} />
          <Slowest />
        </>
      ) : (
        <section className="panel" style={{ flex: 1 }}>
          {error ? (
            <Failure error={error} />
          ) : watched === target && snapshot?.status === "profilerOff" ? (
            <div className="state">
              <b>{t("The profiler is off")}</b>
              <span className="mu">{t("MongoDB records operations in system.profile while the profiler of the database is on.")}</span>
            </div>
          ) : (
            <Waiting label={t("Reading statistics…")} />
          )}
        </section>
      )}
      {asking !== null && (
        <Modal label={t("Change the profiler level?")} onClose={() => setAsking(null)}>
          <h2>{t("Change the profiler level?")}</h2>
          <div>{database} · {active.name}</div>
          <div>{t("The level applies to every client of the database and stays until you change it. Profiling all operations slows a busy server.")}</div>
          <div className="acts">
            <button className="btn" autoFocus onClick={() => setAsking(null)}>{t("Cancel")}</button>
            <button className="btn pri" onClick={() => void set(asking)}>{t(levels[asking])}</button>
          </div>
        </Modal>
      )}
    </main>
  );
}
