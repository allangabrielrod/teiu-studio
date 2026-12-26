import { useEffect } from "react";
import { useT } from "../../app/store";
import { errorDetail, errorMessage } from "../../app/errors";
import type { DbError } from "../../ipc";
import { fileSize } from "./backup";
import { Problem } from "./Problem";
import { useTools } from "./tools";

/** How close to the size a download is when the rest is checking and unpacking. */
const LAST_BYTES = 512 * 1024;

/**
 * What keeps the tools from working. When they can be downloaded, the same panel offers it
 * and follows the download, so that there is one notice and not two.
 */
export function DownloadOffer({ connectionId, problem }: { connectionId: string; problem: DbError | null }) {
  const missing = !!problem;
  const t = useT();
  const { offer, downloading, failure } = useTools();

  useEffect(() => {
    if (missing) void useTools.getState().find(connectionId);
  }, [connectionId, missing]);

  const tools = downloading?.tools ?? (missing && offer?.connectionId === connectionId ? offer.tools : null);
  if (!tools) return problem ? <Problem error={problem} /> : null;
  const names = t("{0} and {1}", ...tools.tools);
  return (
    <section className="panel tool-download" aria-label={t("Download the tools")}>
      <div className="bar" role={problem ? "alert" : undefined}>
        <b>{problem ? errorMessage(t, problem) : t("Download the tools")}</b>
      </div>
      <div className="panel-body">
        {problem?.detail && <div className="mono">{errorDetail(t, problem)}</div>}
        {problem?.hint && <div className="mu">{t(problem.hint)}</div>}
        <div>{t("{0}, version {1}: {2} from {3}.", names, tools.version, fileSize(tools.size), tools.origin)}</div>
        <div className="mu">
          {t(
            tools.id.startsWith("mysql")
              ? "Oracle's own archive, under the GPL. It is checked against a fixed SHA-256 before anything in it is run."
              : "A build published by a third party. It is checked against a fixed SHA-256 before anything in it is run.",
          )}
        </div>
        {downloading ? (
          <>
            <progress aria-label={t("Download progress")} value={downloading.received} max={tools.size} />
            <div className="row">
              <span role="status">
                {downloading.received >= tools.size - LAST_BYTES
                  ? t("Checking and unpacking…")
                  : t("{0} of {1}", fileSize(downloading.received), fileSize(tools.size))}
              </span>
              <button className="btn bad sp" onClick={() => void useTools.getState().cancel()}>{t("Cancel")}</button>
            </div>
          </>
        ) : (
          <div className="row">
            <button className="btn pri" onClick={() => void useTools.getState().download(connectionId, tools)}>{t("Download")}</button>
          </div>
        )}
        {failure && (
          <div className="err" role="alert">
            <b>{errorMessage(t, failure)}</b>
            {failure.detail && <div className="mono">{errorDetail(t, failure)}</div>}
          </div>
        )}
      </div>
    </section>
  );
}

/** What the app downloaded, to be removed. Listed in Settings, under Backups. */
export function DownloadedTools() {
  const t = useT();
  const installed = useTools((s) => s.installed);

  useEffect(() => void useTools.getState().load(), []);

  return (
    <div role="group" aria-label={t("Downloaded tools")}>
      <div className="cap settings-cap">{t("Downloaded tools")}</div>
      {!installed.length && <div className="set mu">{t("Nothing has been downloaded.")}</div>}
      {installed.map((tools) => (
        <div className="set" key={tools.id}>
          <div style={{ flex: 1 }}>
            <b className="mono">{tools.id}</b>
            <div className="mu">{t("{0} on disk", fileSize(tools.size))}</div>
          </div>
          <button className="btn" aria-label={t("Remove {0}", tools.id)} onClick={() => void useTools.getState().remove(tools.id)}>{t("Remove")}</button>
        </div>
      ))}
    </div>
  );
}
