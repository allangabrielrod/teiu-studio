import { useEffect, useState, type FormEvent } from "react";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import { engineOf } from "../../app/engines";
import { api, type BackupContents, type DbError, type ScheduleSettings } from "../../ipc";
import { usePreferences } from "../settings/preferences";
import { Waiting } from "../transfer/Waiting";
import { contentsNames, fileSize, useBackup, when } from "./backup";
import { DumpPanel } from "./DumpPanel";
import { RestorePanel } from "./RestorePanel";
import { DownloadedToolsPanel, DownloadOffer } from "./ToolDownload";
import { nextRun } from "./schedule";
import { errorDetail, errorMessage } from "../../app/errors";

const checks = { verified: "verified", notVerified: "not verified", failed: "failed" };

export function BackupScreen() {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const version = useApp((s) => (s.activeId ? (s.treeVersion[s.activeId] ?? 0) : 0));
  const { problem, failure, restored, running, startedAt, picked, tab } = useBackup();
  const current = useDatabaseName();
  /** Only PostgreSQL has the SQL dump: MySQL's full backups are SQL already. */
  const dumps = engineOf(active).id === "postgres";
  const dump = dumps && tab === "dump";
  const id = active?.id;
  const documents = !!engineOf(active).documents;
  const [databases, setDatabases] = useState<string[]>([]);

  useEffect(() => void useBackup.getState().load(), []);
  useEffect(() => {
    if (id && connected) void useBackup.getState().checkTools(id);
  }, [id, connected]);
  useEffect(() => {
    if (!id || !connected) return setDatabases([]);
    api.treeChildren(id, { kind: "databases" }).then(
      // MongoDB's own databases hold users and replication, which are not backed up.
      (nodes) => setDatabases(nodes.map((n) => n.label).filter((name) => !documents || !["admin", "config", "local"].includes(name))),
      () => setDatabases([]),
    );
  }, [id, connected, version, documents]);

  return (
    <main className="main" style={{ overflow: "auto" }}>
      {connected && problem && <Problem error={problem} />}
      {connected && id && <DownloadOffer connectionId={id} missing={!!problem} />}
      {dumps && (
        <nav className="dump-tabs" aria-label={t("Backup type")}>
          <button className={`tab ${dump ? "" : "on"}`} aria-current={dump ? undefined : "page"} onClick={() => useBackup.getState().showTab("full")}>
            {t("Full backups")}
          </button>
          <button className={`tab ${dump ? "on" : ""}`} aria-current={dump ? "page" : undefined} onClick={() => useBackup.getState().showTab("dump")}>
            {t("SQL dump")}
          </button>
        </nav>
      )}
      {dump ? (
        <DumpPanel key={`${id} ${current}`} database={current} />
      ) : (
        <>
          <div className="panels" style={{ flex: "none" }}>
            <BackUpPanel key={`backup-${id}`} databases={databases} />
            <SchedulePanel key={`schedule-${id}`} databases={databases} />
          </div>
          <BackupList />
          {picked && picked.connectionId === id && <RestorePanel key={JSON.stringify(picked.source)} picked={picked} databases={databases} />}
        </>
      )}
      {failure && failure.connectionId === id && <Problem error={failure.error} />}
      {restored && restored === id && (
        <div role="status" className="done-note">
          {t("Restore finished.")}
        </div>
      )}
      <DownloadedToolsPanel />
      {running && (
        <Waiting title={t(running === "backup" ? "Backing up…" : running === "dump" ? "Exporting SQL dump…" : "Restoring the backup…")} startedAt={startedAt} onCancel={() => void useBackup.getState().cancel()} />
      )}
    </main>
  );
}

function Problem({ error }: { error: DbError }) {
  const t = useT();
  return (
    <div className="err" role="alert" style={{ flex: "none" }}>
      <b>{errorMessage(t, error)}</b>
      {error.detail && <div className="mono" style={{ whiteSpace: "pre-wrap" }}>{errorDetail(t, error)}</div>}
      {error.hint && <div>{t(error.hint)}</div>}
    </div>
  );
}

/** The database to start with: MongoDB's sessions are on the one they sign in to, which is not one to back up. */
function useStartingDatabase(databases: string[]) {
  const current = useDatabaseName();
  return engineOf(useActive()).documents && !databases.includes(current) ? (databases[0] ?? current) : current;
}

function BackUpPanel({ databases }: { databases: string[] }) {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const current = useStartingDatabase(databases);
  const { folder, running } = useBackup();
  const [picked, setPicked] = useState<string | null>(null);
  const [contents, setContents] = useState<BackupContents>("full");
  const [compress, setCompress] = useState(() => usePreferences.getState().values.compressBackups);
  const [encrypt, setEncrypt] = useState(() => usePreferences.getState().values.encryptBackups);
  const [password, setPassword] = useState("");
  const [repeated, setRepeated] = useState("");
  const database = picked && databases.includes(picked) ? picked : current;
  const documents = !!engineOf(active).documents;
  /** SQL Server writes the whole database to its own disk, unencrypted. */
  const onServer = engineOf(active).id === "sqlserver";
  const encrypted = encrypt && !onServer;
  const unmatched = encrypted && (!password || password !== repeated);

  const backUp = () => {
    // Kept here no longer than the request needs it.
    setPassword("");
    setRepeated("");
    void useBackup.getState().backUp(active!.id, { database, contents: onServer ? "full" : contents, compress, encryption: encrypted ? password : null });
  };

  return (
    <section className="panel" style={{ flex: 1, flexShrink: 0 }} aria-label={t("Back up now")}>
      <div className="bar"><b>{t("Back up now")}</b></div>
      <div className="panel-body two">
        <label className="field">
          {t("Database")}
          <select value={database} disabled={!connected} onChange={(e) => setPicked(e.target.value)}>
            {!databases.includes(database) && <option value={database}>{database}</option>}
            {databases.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <label className="field">
          {t("Contents")}
          <select value={onServer ? "full" : contents} onChange={(e) => setContents(e.target.value as BackupContents)}>
            {Object.entries(contentsNames).filter(([value]) => !documents || value === "full").map(([value, name]) => <option key={value} value={value} disabled={onServer && value !== "full"}>{t(documents ? "Documents and indexes" : name)}</option>)}
          </select>
        </label>
        {onServer ? (
          <span className="mu wide">{t("The server writes the file in its own backup folder, on its own disk. It does not reach this computer, and Teiú Studio cannot copy or delete it.")}</span>
        ) : (
          <div className="field" style={{ gridColumn: "1 / -1" }}>
            {t("Save to")}
            <div className="row">
              <input aria-label={t("Save to")} readOnly value={folder} title={folder} />
              <button className="btn" onClick={() => void useBackup.getState().chooseFolder()}>{t("Choose…")}</button>
            </div>
          </div>
        )}
        <div className="checks">
          <label className="check">
            <input type="checkbox" checked={compress} onChange={(e) => setCompress(e.target.checked)} />
            {t("Compress")}
          </label>
          {!onServer && (
            <label className="check">
              <input type="checkbox" checked={encrypt} onChange={(e) => setEncrypt(e.target.checked)} />
              {t("Encrypt with a password")}
            </label>
          )}
        </div>
        {onServer && <span className="mu wide">{t("Express editions cannot compress. A password cannot encrypt the file: protect it on the server.")}</span>}
        {encrypted && (
          <>
            <label className="field">
              {t("Backup password")}
              <input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </label>
            <label className="field">
              {t("Repeat the password")}
              <input type="password" autoComplete="new-password" value={repeated} onChange={(e) => setRepeated(e.target.value)} />
            </label>
            <span className="mu wide">{t("Teiú Studio does not keep this password. Without it the backup cannot be restored.")}</span>
          </>
        )}
        {engineOf(active).id === "mysql" && <span className="mu wide">{t("Only InnoDB tables are copied as they were at one moment.")}</span>}
        {documents && <span className="mu wide">{t("Writes made during the backup may be in it only in part.")}</span>}
        <button className="btn pri wide" disabled={!connected || !!running || unmatched} onClick={backUp}>
          {t("Back up {0}", database)}
        </button>
      </div>
    </section>
  );
}

function SchedulePanel({ databases }: { databases: string[] }) {
  const t = useT();
  const active = useActive();
  const language = useApp((s) => s.language);
  const current = useStartingDatabase(databases);
  const saved = useBackup((s) => s.schedules.find((x) => x.connectionId === active?.id));
  const defaults = usePreferences((s) => s.values);
  /** What is chosen while the schedule is off. */
  const [draft, setDraft] = useState<Partial<ScheduleSettings>>({});
  const database = saved?.database ?? draft.database ?? current;
  /** Files on the server's disk cannot be removed from here, so all are kept. */
  const onServer = engineOf(active).id === "sqlserver";
  const keep = onServer ? null : saved ? saved.keep : draft.keep !== undefined ? draft.keep : defaults.backupsToKeep;

  const change = (chosen: Partial<ScheduleSettings>, repeat = saved?.repeat) => {
    setDraft({ ...draft, ...chosen });
    if (!repeat) return;
    const compress = saved?.compress ?? defaults.compressBackups;
    void useBackup.getState().saveSchedule(active!.id, { database, keep, repeat, compress, ...chosen });
  };
  const repeat = (value: string) => {
    if (value !== "off") return change({}, value as ScheduleSettings["repeat"]);
    setDraft({ database, keep });
    void useBackup.getState().saveSchedule(active!.id, null);
  };

  return (
    <section className="panel" style={{ width: 360, flexShrink: 0 }} aria-label={t("Schedule")}>
      <div className="bar"><b>{t("Schedule")}</b><span className={`chip sp ${saved ? "on" : ""}`}>{t(saved ? "On" : "Off")}</span></div>
      <div className="panel-body">
        <label className="field">
          {t("Repeat")}
          <select value={saved?.repeat ?? "off"} disabled={!active} onChange={(e) => repeat(e.target.value)}>
            <option value="off">{t("Off")}</option>
            <option value="daily">{t("Every day at 02:00")}</option>
            <option value="weekly">{t("Every week")}</option>
          </select>
        </label>
        <label className="field">
          {t("Database to back up")}
          <select value={database} disabled={!active} onChange={(e) => change({ database: e.target.value })}>
            {!databases.includes(database) && <option value={database}>{database}</option>}
            {databases.map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        {!onServer && (
          <label className="field">
            {t("Keep")}
            <select value={keep ?? "all"} disabled={!active} onChange={(e) => change({ keep: e.target.value === "all" ? null : Number(e.target.value) })}>
              <option value="7">{t("Last 7 backups")}</option>
              <option value="30">{t("Last 30 backups")}</option>
              <option value="all">{t("All backups")}</option>
            </select>
          </label>
        )}
        {saved && <div>{t("Next backup: {0}", when(language, nextRun(saved)))}</div>}
        <div className="mu">{t("Scheduled backups run only while Teiú Studio and your computer are on.")}</div>
        <div className="mu">{t("A missed backup runs once, when Teiú Studio is next open.")}</div>
        {onServer ? (
          <div className="mu">{t("Every backup stays on the server's disk. Remove old files there.")}</div>
        ) : (
          <>
            <div className="mu">{t("Scheduled backups are not encrypted, because Teiú Studio keeps no backup password.")}</div>
            <div className="mu">{t("Only backups made by the schedule are removed.")}</div>
          </>
        )}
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
  /** MySQL and MongoDB have no tool that reads a backup back without restoring it, so less is checked. */
  const mysql = ["mysql", "mongodb"].includes(engineOf(active).id);
  const onServer = engineOf(active).id === "sqlserver";
  /** The path typed to restore a file of the server's disk; `null` while not asked. */
  const [path, setPath] = useState<string | null>(null);

  const restoreFile = () => {
    if (!onServer) return void useBackup.getState().chooseFile(active!.id, current);
    setPath("");
  };
  const restorePath = (e: FormEvent) => {
    e.preventDefault();
    const typed = path!.trim();
    useBackup.getState().pick({ connectionId: active!.id, source: { kind: "server", path: typed }, label: typed, database: current, encrypted: false, contents: "full" });
    setPath(null);
  };

  return (
    <section className="panel" style={{ flex: 1, minHeight: 160 }} aria-label={t("Backups")}>
      <div className="bar">
        <b>{t("Backups")}</b>
        <button className="btn sp" disabled={!connected || !!running} onClick={restoreFile}>
          {t(onServer ? "Restore from a server file…" : "Restore from file…")}
        </button>
      </div>
      {onServer && path !== null && (
        <form className="row panel-note server-file" onSubmit={restorePath}>
          <label className="field">
            {t("Path of the file on the server")}
            <input autoFocus value={path} onChange={(e) => setPath(e.target.value)} />
          </label>
          <button type="submit" className="btn" disabled={!path.trim()}>{t("Continue")}</button>
          <button type="button" className="btn" onClick={() => setPath(null)}>{t("Cancel")}</button>
        </form>
      )}
      <div className="history">
        <table>
          <thead>
            <tr><th>{t("when")}</th><th>{t("database")}</th><th>{t("type")}</th><th>{t("size")}</th><th>{t("check")}</th><th /></tr>
          </thead>
          <tbody>
            {own.map((b) => (
              <tr key={b.id}>
                <td title={b.path}>{when(language, b.createdAt)}</td>
                <td>
                  {b.database}
                  {onServer && b.path && <div className="mono mu server-path">{b.path}</div>}
                </td>
                <td>{t(b.contents === "full" ? "Full" : contentsNames[b.contents])}{b.scheduled && ` · ${t("Scheduled")}`}</td>
                <td>{b.size === null ? "—" : fileSize(b.size)}</td>
                <td><span className={`chip ${b.check === "verified" ? "on" : b.check === "failed" ? "bad" : ""}`}>{t(mysql && b.check === "verified" ? "complete" : checks[b.check])}</span></td>
                <td>
                  {b.path ? (
                    <button
                      className="btn row-btn"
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
        {onServer && own.length > 0 && <div className="mu panel-note">{t("Verified means that the server read the file back and checked it. It was not restored to test it.")}</div>}
        {mysql && own.length > 0 && <div className="mu panel-note">{t("Complete means that the file was read back to its end. It was not restored to test it.")}</div>}
      </div>
    </section>
  );
}
