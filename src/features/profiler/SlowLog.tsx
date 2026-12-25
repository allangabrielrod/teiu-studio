import { useCallback, useEffect, useState } from "react";
import { errorMessage } from "../../app/errors";
import { useApp, useT } from "../../app/store";
import { api, toDbError, type DbError, type SlowLog } from "../../ipc";
import { Failure, Waiting } from "../results/ResultsPanel";
import { formatMs } from "./profiler";

/** A command the server cut short or whose secrets are hidden cannot be run again. */
const runnable = (command: string) => !command.includes("<redacted>") && !/\.\.\. \(\d+ more/.test(command);

/** The slow log of a Redis server, read when the screen opens and on request. */
export function SlowLogScreen({ id }: { id: string }) {
  const t = useT();
  const language = useApp((s) => s.language);
  const copyToEditor = useApp((s) => s.copyToEditor);
  const [log, setLog] = useState<SlowLog | null>(null);
  const [error, setError] = useState<DbError | null>(null);

  const read = useCallback(async () => {
    setError(null);
    try {
      setLog(await api.slowLog(id));
    } catch (failure) {
      setError(toDbError(failure));
    }
  }, [id]);
  useEffect(() => void read(), [read]);

  if (!log) {
    return (
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          {error ? <Failure error={error} /> : <Waiting label={t("Reading statistics…")} />}
        </section>
      </main>
    );
  }
  const nodes = log.commands.some((c) => c.node);
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="bar">
          <b>{t("Slow commands")}</b>
          {log.thresholdMicros !== null && (
            <span className="mu">
              {log.thresholdMicros < 0 ? t("The slow log is turned off on this server.") : t("Commands slower than {0} are logged.", formatMs(log.thresholdMicros / 1000))}
            </span>
          )}
          <button className="btn sp" onClick={() => void read()}>{t("Refresh")}</button>
        </div>
        {error && <div className="err" role="alert">{errorMessage(t, error)}</div>}
        {log.commands.length === 0 ? (
          <div className="state"><span className="mu">{t("The slow log is empty.")}</span></div>
        ) : (
          <div className="history">
            <table>
              <thead>
                <tr>
                  <th>{t("time")}</th>
                  <th>{t("duration")}</th>
                  <th>{t("command")}</th>
                  <th>{t("client")}</th>
                  {nodes && <th>{t("node")}</th>}
                  <th />
                </tr>
              </thead>
              <tbody>
                {log.commands.map((c, i) => (
                  <tr key={i}>
                    <td>{new Date(c.at * 1000).toLocaleString(language)}</td>
                    <td>{formatMs(c.micros / 1000)}</td>
                    <td className="query mono" title={c.command}>{c.command}</td>
                    <td>{c.client}</td>
                    {nodes && <td>{c.node}</td>}
                    <td>{runnable(c.command) && <button className="link" onClick={() => copyToEditor(c.command)}>{t("Copy to editor")}</button>}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </main>
  );
}
