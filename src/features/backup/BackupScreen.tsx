import { useEffect, useState } from "react";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import { api, type BackupContents, type DbError } from "../../ipc";
import { Waiting } from "../transfer/Waiting";
import { contentsNames, fileSize, useBackup, when } from "./backup";
import { RestorePanel } from "./RestorePanel";

const checks = { verified: "verified", notVerified: "not verified", failed: "failed" };

export function BackupScreen() {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const version = useApp((s) => (s.activeId ? (s.treeVersion[s.activeId] ?? 0) : 0));
  const { problem, failure, restored, running, startedAt, picked } = useBackup();
  const id = active?.id;
  const [databases, setDatabases] = useState<string[]>([]);

  useEffect(() => void useBackup.getState().load(), []);
  useEffect(() => {
    if (id && connected) void useBackup.getState().checkTools(id);
  }, [id, connected]);
  useEffect(() => {
    if (!id || !connected) return setDatabases([]);
    api.treeChildren(id, { kind: "databases" }).then(
      (nodes) => setDatabases(nodes.map((n) => n.label)),
      () => setDatabases([]),
    );
  }, [id, connected, version]);

  return (
    <main className="main" style={{ overflow: "auto" }}>
      {connected && problem && <Problem error={problem} />}
      <div style={{ display: "flex", gap: 10, flex: "none" }}>
        <BackUpPanel key={id} databases={databases} />
        <SchedulePanel />
      </div>
      <BackupList />
      {picked && picked.connectionId === id && <RestorePanel key={JSON.stringify(picked.source)} picked={picked} databases={databases} />}
      {failure && failure.connectionId === id && <Problem error={failure.error} />}
      {restored && restored === id && (
        <div role="status" style={{ padding: "12px 16px", borderRadius: 10, background: "var(--selected)", color: "var(--on-selected)" }}>
          {t("Restore finished.")}
        </div>
      )}
      {running && (
        <Waiting title={t(running === "backup" ? "Backing up…" : "Restoring the backup…")} startedAt={startedAt} onCancel={() => void useBackup.getState().cancel()} />
      )}
    </main>
  );
}

function Problem({ error }: { error: DbError }) {
  const t = useT();
  return (
    <div className="err" role="alert" style={{ flex: "none" }}>
      <b>{t(error.message)}</b>
      {error.detail && <div className="mono" style={{ whiteSpace: "pre-wrap" }}>{error.detail}</div>}
      {error.hint && <div>{t(error.hint)}</div>}
    </div>
  );
}

function BackUpPanel({ databases }: { databases: string[] }) {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const current = useDatabaseName();
  const { folder, running } = useBackup();
  const [picked, setPicked] = useState<string | null>(null);
  const [contents, setContents] = useState<BackupContents>("full");
  const [compress, setCompress] = useState(true);
  const [encrypt, setEncrypt] = useState(false);
  const [password, setPassword] = useState("");
  const [repeated, setRepeated] = useState("");
  const database = picked && databases.includes(picked) ? picked : current;
  const unmatched = encrypt && (!password || password !== repeated);

  const backUp = () => {
    // Kept here no longer than the request needs it.
    setPassword("");
    setRepeated("");
    void useBackup.getState().backUp(active!.id, { database, contents, compress, encryption: encrypt ? password : null });
  };

  return (
    <section className="panel" style={{ flex: 1, flexShrink: 0 }} aria-label={t("Back up now")}>
      <div className="bar"><b>{t("Back up now")}</b></div>
      <div style={{ padding: 14, display: "grid", gridTemplateColumns: "repeat(2, minmax(0, 1fr))", gap: 12 }}>
        <label className="field">
          {t("Database")}
          <select value={database} disabled={!connected} onChange={(e) => setPicked(e.target.value)}>
            {!databases.includes(database) && <option value={database}>{database}</option>}
            {databases.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <label className="field">
          {t("Contents")}
          <select value={contents} onChange={(e) => setContents(e.target.value as BackupContents)}>
            {Object.entries(contentsNames).map(([value, name]) => <option key={value} value={value}>{t(name)}</option>)}
          </select>
        </label>
        <div className="field">
          {t("Save to")}
          <div style={{ display: "flex", gap: 6 }}>
            <input aria-label={t("Save to")} readOnly value={folder} title={folder} style={{ flex: 1, minWidth: 0 }} />
            <button className="btn" onClick={() => void useBackup.getState().chooseFolder()}>{t("Choose…")}</button>
          </div>
        </div>
        <div style={{ display: "flex", flexDirection: "column", justifyContent: "flex-end", gap: 6 }}>
          <label className="check">
            <input type="checkbox" checked={compress} onChange={(e) => setCompress(e.target.checked)} />
            {t("Compress")}
          </label>
          <label className="check">
            <input type="checkbox" checked={encrypt} onChange={(e) => setEncrypt(e.target.checked)} />
            {t("Encrypt with a password")}
          </label>
        </div>
        {encrypt && (
          <>
            <label className="field">
              {t("Backup password")}
              <input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </label>
            <label className="field">
              {t("Repeat the password")}
              <input type="password" autoComplete="new-password" value={repeated} onChange={(e) => setRepeated(e.target.value)} />
            </label>
            <span className="mu wide">{t("teiu studio does not keep this password. Without it the backup cannot be restored.")}</span>
          </>
        )}
        <button className="btn pri wide" style={{ justifyContent: "center" }} disabled={!connected || !!running || unmatched} onClick={backUp}>
          {t("Back up {0}", database)}
        </button>
      </div>
    </section>
  );
}

/** Scheduling does not exist yet, so its controls are shown disabled. */
function SchedulePanel() {
  const t = useT();
  return (
    <section className="panel" style={{ width: 360, flexShrink: 0 }} aria-label={t("Schedule")}>
      <div className="bar"><b>{t("Schedule")}</b><span className="chip sp">{t("Off")}</span></div>
      <div style={{ padding: 14, display: "flex", flexDirection: "column", gap: 12 }}>
        <label className="field">
          {t("Repeat")}
          <select disabled><option>{t("Off")}</option></select>
        </label>
        <label className="field">
          {t("Keep")}
          <select disabled><option>{t("Last 7 backups")}</option></select>
        </label>
        <div className="mu">{t("Not available yet")}</div>
        <div className="mu">{t("Scheduled backups run only while teiu studio and your computer are on.")}</div>
      </div>
    </section>
  );
}

function BackupList() {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const language = useApp((s) => s.language);
  const current = useDatabaseName();
  const { backups, running } = useBackup();
  const own = backups.filter((b) => b.connectionId === active?.id);

  return (
    <section className="panel" style={{ flex: 1, minHeight: 160 }} aria-label={t("Backups")}>
      <div className="bar">
        <b>{t("Backups")}</b>
        <button className="btn sp" disabled={!connected || !!running} onClick={() => void useBackup.getState().chooseFile(active!.id, current)}>
          {t("Restore from file…")}
        </button>
      </div>
      <div className="history">
        <table>
          <thead>
            <tr><th>{t("when")}</th><th>{t("database")}</th><th>{t("type")}</th><th>{t("size")}</th><th>{t("check")}</th><th /></tr>
          </thead>
          <tbody>
            {own.map((b) => (
              <tr key={b.id}>
                <td title={b.path}>{when(language, b.createdAt)}</td>
                <td>{b.database}</td>
                <td>{t(b.contents === "full" ? "Full" : contentsNames[b.contents])}</td>
                <td>{b.size === null ? "—" : fileSize(b.size)}</td>
                <td><span className={`chip ${b.check === "verified" ? "on" : b.check === "failed" ? "bad" : ""}`}>{t(checks[b.check])}</span></td>
                <td>
                  {b.path ? (
                    <button
                      className="btn"
                      style={{ height: 24 }}
                      disabled={!connected || !!running}
                      onClick={() =>
                        useBackup.getState().pick({
                          connectionId: b.connectionId,
                          source: { kind: "backup", id: b.id },
                          label: when(language, b.createdAt),
                          database: b.database,
                          encrypted: b.encrypted,
                          contents: b.contents,
                        })
                      }
                    >
                      {t("Restore…")}
                    </button>
                  ) : (
                    <span className="mu">—</span>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {own.length === 0 && <div className="state"><span className="mu">{t("No backups yet")}</span></div>}
      </div>
    </section>
  );
}
