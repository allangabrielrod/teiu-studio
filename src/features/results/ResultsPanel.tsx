import { useEffect, useState } from "react";
import { engineOf, worksWith } from "../../app/engines";
import { useBackup } from "../backup/backup";
import { useActive, useApp, useT } from "../../app/store";
import type { DbError } from "../../ipc";
import { walker } from "../../theme";
import { ConnectionError } from "../connections/ConnectionError";
import { ConnectionHistory } from "../history/ConnectionHistory";
import { RunProfile } from "../profiler/RunProfile";
import { canExport } from "../transfer/export";
import { ConfirmDialog } from "./ConfirmDialog";
import { Grid } from "./Grid";
import type { Run } from "./run";
import { Art } from "../../theme/Art";
import { errorDetail, errorMessage } from "../../app/errors";

type Mode = "split" | "max" | "hidden";

export function ResultsPanel({ mode, setMode }: { mode: Mode; setMode(mode: Mode): void }) {
  const t = useT();
  const active = useActive();
  const run = useApp((s) => {
    const current = s.runs[s.tabId];
    return current && current.connectionId === s.activeId ? current : undefined;
  });
  const { run: execute, decline } = useApp();
  const toggle = (value: Mode) => setMode(mode === value ? "split" : value);
  const [view, setView] = useState<"results" | "history" | "profile">("results");
  const show = (next: typeof view) => { setView(next); if (mode === "hidden") setMode("split"); };
  // A run that starts takes the user to its outcome.
  useEffect(() => {
    if (run?.status === "running") setView("results");
  }, [run?.seq, run?.status]);

  let summary = "";
  if (run?.status === "done") {
    // CQL does not say how many rows a write changed.
    const counted = run.columns ? t("{0} rows", run.rows.length) : engineOf(active).id === "cassandra" ? "" : t("{0} rows affected", run.affected);
    const cut = run.truncated ? ` · ${t("showing the first {0}", run.rows.length)}` : "";
    summary = [`${counted}${cut}`, `${Math.round(run.elapsedMs)} ms`].filter(Boolean).join(" · ");
  }

  return (
    <section className={mode === "hidden" ? "panel" : "panel results"} style={{ flex: mode === "hidden" ? "none" : 1, height: mode === "hidden" ? 51 : undefined }}>
      <div className="bar">
        <button className={`tab ${view === "results" ? "on" : ""}`} aria-pressed={view === "results"} onClick={() => show("results")}>{t("Results")}</button>
        <button className={`tab ${view === "history" ? "on" : ""}`} aria-pressed={view === "history"} onClick={() => show("history")}>{t("History")}</button>
        <button className={`tab ${view === "profile" ? "on" : ""}`} aria-pressed={view === "profile"} onClick={() => show("profile")}>{t("Profile")}</button>
        <span className="sp mu">{view === "results" ? summary : ""}</span>
        <button className="btn" disabled={view !== "results" || !canExport(run) || engineOf(active).keyValue} onClick={() => useApp.getState().show({ name: "transfer" })}>{t("Export")}</button>
        <button className="btn" aria-pressed={mode === "max"} onClick={() => toggle("max")}>{t(mode === "max" ? "Restore" : "Maximize")}</button>
        <button className="btn" aria-pressed={mode === "hidden"} onClick={() => toggle("hidden")}>{t(mode === "hidden" ? "Show" : "Hide")}</button>
      </div>
      {mode !== "hidden" && active && (view === "history" ? <ConnectionHistory connectionId={active.id} />
        : view === "profile" ? <RunProfile run={run} />
        : <Body run={run} />)}
      {run?.status === "confirm" && (
        <ConfirmDialog sql={run.sql} risks={run.risks} onConfirm={() => void execute(run.sql, true)} onCancel={decline} />
      )}
    </section>
  );
}

function Body({ run }: { run: Run | undefined }) {
  const t = useT();
  const active = useActive()!;
  const { connected, connecting, connectError, open, show } = useApp();

  const failedToConnect = connectError ?? (run?.error?.kind === "connection" ? run.error : null);
  if (connecting === active.id) return <Waiting label={t("Connecting…")} />;
  if (failedToConnect) {
    return (
      <div className="state">
        <ConnectionError
          title={t("Could not connect to {0}", active.name)}
          error={failedToConnect}
          tunneled={!!active.ssh}
          onTrust={(key) => void useApp.getState().trustHostKey(active.id, key)}
        />
        <div className="row">
          <button className="btn pri" onClick={() => void useApp.getState().close(active.id).then(() => open(active.id))}>{t("Retry")}</button>
          <button className="btn" onClick={() => show({ name: "form", id: active.id })}>{t("Edit connection")}</button>
        </div>
      </div>
    );
  }
  if (!connected[active.id]) {
    return <div className="state"><button className="btn pri" onClick={() => void open(active.id)}>{t("Connect")}</button><span className="mu">{t("Not connected")}</span></div>;
  }
  if (!run) return <div className="state"><span className="mu">{t("Press Run")}</span></div>;

  switch (run.status) {
    case "running":
      return <Running startedAt={run.startedAt} onCancel={() => void useApp.getState().cancel()} />;
    case "confirm":
    case "declined":
      return <div className="state"><span className="mu">{t("Nothing was run.")}</span></div>;
    case "failed":
      return <Failure error={run.error!} />;
    case "done":
      if (!run.columns) {
        return (
          <div className="state" role="status">
            <b>{engineOf(active).id === "cassandra" ? t("Done. Cassandra does not say how many rows changed.") : t("{0} rows affected", run.affected)}</b>
            {run.destructive && <BackupOffer />}
          </div>
        );
      }
      if (run.rows.length === 0) {
        return (
          <div className="state">
            <b>{t("0 rows")}</b>
            <span className="mu">{t("The query ran, and no rows matched.")}</span>
            {run.destructive && <BackupOffer />}
          </div>
        );
      }
      return (
        <>
          {run.destructive && worksWith(engineOf(active), "backup") && <div className="bar"><BackupOffer /></div>}
          <Grid columns={run.columns} rows={run.rows} clipped={run.clipped} />
        </>
      );
  }
}

function BackupOffer() {
  const t = useT();
  const active = useActive();
  if (!worksWith(engineOf(active), "backup")) return null;
  return (
    <>
      <span className="mu">{t("Restore from a backup if this was a mistake.")}</span>
      <button
        className="btn"
        onClick={() => {
          // Restoring is on the full backups, not on the SQL dump the screen opens with.
          useBackup.getState().showTab("full");
          useApp.getState().show({ name: "backup" });
        }}
      >
        {t("Open backups")}
      </button>
    </>
  );
}

export function Waiting({ label, children }: { label: string; children?: React.ReactNode }) {
  const theme = useApp((s) => s.theme);
  return (
    <div className="state" role="status">
      <Art className="wait" svg={walker(theme)} height={56} />
      <b>{label}</b>
      {children}
    </div>
  );
}

/** A statement on the server: the elapsed time and a way to cancel it. */
export function Running({ startedAt, onCancel }: { startedAt: number; onCancel(): void }) {
  const t = useT();
  const [now, setNow] = useState(() => performance.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(performance.now()), 100);
    return () => clearInterval(timer);
  }, []);
  return (
    <Waiting label={t("Running query…")}>
      <span className="mu">{(Math.max(0, now - startedAt) / 1000).toFixed(1)} s</span>
      <button className="btn bad" onClick={onCancel}>{t("Cancel query")}</button>
    </Waiting>
  );
}

export function Failure({ error }: { error: DbError }) {
  const t = useT();
  const active = useActive()!;
  if (error.kind === "cancelled") {
    return <div className="state"><b>{t("Query cancelled")}</b>{error.hint && <span className="mu">{t(error.hint)}</span>}</div>;
  }
  if (error.kind === "readOnly") {
    return (
      <div className="state">
        <div className="err" role="alert">
          <b>{t("Blocked: this connection is read-only")}</b>
          <div>{active.readOnly ? t("Edit the connection to allow writing.") : errorMessage(t, error)}</div>
        </div>
      </div>
    );
  }
  return (
    <div className="state">
      <div className="err" role="alert">
        <b>{t("Query failed")}{error.line ? ` · ${t("Line {0}", error.line)}` : ""}</b>
        <div className="mono">{errorMessage(t, error)}</div>
        {error.detail && <div>{errorDetail(t, error)}</div>}
        {error.hint && <div>{t(error.hint)}</div>}
      </div>
    </div>
  );
}
