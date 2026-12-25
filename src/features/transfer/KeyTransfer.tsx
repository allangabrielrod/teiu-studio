import { useEffect, useState } from "react";
import { errorMessage } from "../../app/errors";
import { useActive, useApp, useT } from "../../app/store";
import { api } from "../../ipc";
import { ConfirmDialog } from "../results/ConfirmDialog";
import { useKeyTransfer } from "./keys";
import { Waiting } from "./Waiting";

const body = { padding: 16, display: "flex", flexDirection: "column", gap: 12 } as const;

/** Import and export of the keys of a key-value connection, as a JSON file. */
export function KeyTransfer() {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const writable = useApp((s) => !!s.activeId && !!s.writable[s.activeId]);
  const { file, running, startedAt, pending, result, choose, exportKeys, importKeys, decline, cancel } = useKeyTransfer();
  const [pattern, setPattern] = useState("*");

  useEffect(
    () => api.onFileDrop(useKeyTransfer.getState().pick, (error) => useApp.getState().notifyError(error)),
    [],
  );

  const locked = !!active && active.environment === "production" && !writable;
  const blocked = !!active && (active.readOnly || locked);
  const json = !file || file.format === "json";

  return (
    <main className="main">
      <div style={{ display: "flex", gap: 10, alignItems: "flex-start" }}>
        <section className="panel" style={{ flex: 1 }} aria-label={t("Import")}>
          <div className="bar"><b>{t("Import")}</b></div>
          <div style={body}>
            <div className="drop">{file ? <b>{file.name}</b> : t("Drop a JSON file of keys here")}</div>
            {!json && <span className="err" role="alert">{t("Keys are imported from a JSON file.")}</span>}
            <span className="mu">{t("Keys are written one by one: if the import stops, those already written stay.")}</span>
            <button className="btn" style={{ justifyContent: "center" }} disabled={!connected || !!running} onClick={() => void choose()}>
              {t("Choose file")}
            </button>
            {blocked && <span className="mu">{t(active.readOnly ? "This connection is read-only" : "Read-only until you enable writing.")}</span>}
            {locked && !active.readOnly && connected && (
              <button className="btn" style={{ justifyContent: "center" }} onClick={() => void useApp.getState().setWritable(true)}>
                {t("Enable writing")}
              </button>
            )}
            <button className="btn pri" style={{ justifyContent: "center" }} disabled={!file || !json || !connected || blocked || !!running} onClick={() => void importKeys(active!.id)}>
              {t("Import file")}
            </button>
            {result && ("keys" in result ? (
              <div role="status">{t("Imported {0} keys from {1}", result.keys, result.file)}</div>
            ) : (
              <div className="err" role="alert">
                <b>{t(result.error.partial ? "Part of the file was imported and stays in the database." : "Nothing was imported.")}</b>
                <div className="mono">{errorMessage(t, result.error)}</div>
              </div>
            ))}
          </div>
        </section>
        <section className="panel" style={{ flex: 1 }} aria-label={t("Export")}>
          <div className="bar"><b>{t("Export")}</b></div>
          <div style={body}>
            <label className="field">
              {t("Key pattern")}
              <input className="mono" value={pattern} onChange={(e) => setPattern(e.target.value)} autoCapitalize="off" autoComplete="off" spellCheck={false} />
            </label>
            <span className="mu">{t("Strings, hashes, lists, sets and sorted sets are written to a JSON file, with their expiry.")}</span>
            <button className="btn pri" style={{ justifyContent: "center" }} disabled={!connected || !!running} onClick={() => void exportKeys(active!.id, pattern)}>
              {t("Export file")}
            </button>
          </div>
        </section>
      </div>
      {running && startedAt > 0 && (
        <Waiting title={t(running === "export" ? "Exporting…" : "Importing…")} startedAt={startedAt} onCancel={() => void cancel()} />
      )}
      {pending && pending.connectionId === active?.id && (
        <ConfirmDialog
          title="Replace existing keys?"
          action="Replace keys"
          sql={pending.names.join("\n")}
          risks={[]}
          note={t("{0} keys of the file exist already. Their values are replaced, and this cannot be undone.", pending.existing)}
          onConfirm={() => void importKeys(pending.connectionId, true)}
          onCancel={decline}
        />
      )}
    </main>
  );
}
