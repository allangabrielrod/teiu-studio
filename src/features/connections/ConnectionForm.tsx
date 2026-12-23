import { useRef, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api, toDbError, type Environment, type Profile, type SslMode } from "../../ipc";
import { walker } from "../../theme";

const engines = [["PG", "PostgreSQL"], ["MY", "MySQL"], ["MS", "SQL Server"], ["OR", "Oracle"], ["MG", "MongoDB"], ["RD", "Redis"], ["CS", "Cassandra"]];
const sslModes: [SslMode, string][] = [["off", "Off"], ["prefer", "Prefer"], ["require", "Require"], ["verify-full", "Verify full"]];
const environments: [Environment, string][] = [["development", "Development"], ["staging", "Staging"], ["production", "Production"]];

const blank: Profile = { id: "", name: "", host: "localhost", port: 5432, database: "postgres", user: "", ssl: "prefer", environment: "development", readOnly: false };

type Result = { ok: true } | { ok: false; message: string; hint: string | null } | null;

export function ConnectionForm({ id }: { id: string | null }) {
  const t = useT();
  const { connections, theme, show, saved, askDelete } = useApp();
  const [profile, setProfile] = useState<Profile>(() => connections.find((c) => c.id === id) ?? blank);
  const [port, setPort] = useState(String(profile.port));
  const [password, setPassword] = useState("");
  const [result, setResult] = useState<Result>(null);
  const [busy, setBusy] = useState("");
  /** Raised by Cancel, so a late answer is ignored. */
  const attempt = useRef(0);

  const set = <K extends keyof Profile>(key: K, value: Profile[K]) => {
    setProfile((p) => ({ ...p, [key]: value }));
    setResult(null);
  };

  const submit = async (save: boolean) => {
    const current = ++attempt.current;
    const value = { ...profile, name: profile.name.trim() || profile.database, port: Number(port) };
    // Blank on an existing connection keeps the stored password.
    const secret = id && !password ? null : password;
    setResult(null);
    setBusy(t(save ? "Connecting…" : "Testing the connection…"));
    try {
      await api.testConnection(value, secret);
      if (current !== attempt.current) return;
      if (save) await saved(await api.saveConnection(value, secret));
      else setResult({ ok: true });
    } catch (error) {
      if (current === attempt.current) {
        const { message, hint } = toDbError(error);
        setResult({ ok: false, message, hint });
      }
    } finally {
      if (current === attempt.current) setBusy("");
    }
  };

  const text = (label: string, value: string, change: (v: string) => void, props: React.InputHTMLAttributes<HTMLInputElement> = {}) => (
    <label className="field">
      {t(label)}
      <input value={value} onChange={(e) => change(e.target.value)} autoComplete="off" autoCapitalize="off" spellCheck={false} {...props} />
    </label>
  );

  const pills = <T extends string>(label: string, options: [T, string][], value: T, change: (v: T) => void) => (
    <div className="field wide">
      {t(label)}
      <div style={{ display: "flex", gap: 6 }} role="group" aria-label={t(label)}>
        {options.map(([option, name]) => (
          <button type="button" key={option} className={`pill ${value === option ? "on" : ""}`} aria-pressed={value === option} onClick={() => change(option)}>
            {t(name)}
          </button>
        ))}
      </div>
    </div>
  );

  return (
    <main className="main">
      <div style={{ display: "flex", gap: 10, flex: 1, minHeight: 0 }}>
        <section className="panel" style={{ width: 260, padding: 8, gap: 4 }}>
          <div className="cap">{t("Database type")}</div>
          {engines.map(([code, name], i) => (
            <button key={code} className="type-button" aria-pressed={i === 0} disabled={i !== 0} title={i === 0 ? undefined : t("Only PostgreSQL for now.")}>
              <span className={`ic srv db-${code}`} aria-hidden="true" />
              {name}
            </button>
          ))}
        </section>
        <section className="panel" style={{ flex: 1 }}>
          <div className="bar"><b>PostgreSQL</b></div>
          <form className="form-grid" onSubmit={(e) => { e.preventDefault(); void submit(true); }}>
            {text("Connection name", profile.name, (v) => set("name", v), { placeholder: profile.database, autoFocus: true })}
            {text("Host", profile.host, (v) => set("host", v), { required: true })}
            {text("Port", port, setPort, { required: true, type: "number", min: 1, max: 65535 })}
            {text("Database", profile.database, (v) => set("database", v), { required: true })}
            {text("User", profile.user, (v) => set("user", v), { required: true })}
            {text("Password", password, setPassword, { type: "password", placeholder: id ? t("Saved. Leave blank to keep it") : "" })}
            {pills("SSL mode", sslModes, profile.ssl, (v) => set("ssl", v))}
            {profile.ssl === "require" && <div className="mu wide">{t("Require does not check the server certificate. Use Verify full to check it.")}</div>}
            {pills("Environment", environments, profile.environment, (v) => set("environment", v))}
            <label className="check wide">
              <input type="checkbox" checked={profile.readOnly} onChange={(e) => set("readOnly", e.target.checked)} />
              {t("Read-only connection")}
            </label>
            <div className="mu wide">{t("Passwords are saved in your system's password store: Windows Credential Manager, macOS Keychain or the Linux keyring.")}</div>
            {result?.ok && <div role="status" className="ok wide">{t("Connection works.")}</div>}
            {result && !result.ok && (
              <div role="alert" className="err wide"><b>{t("Could not connect.")}</b><div className="mono">{result.message}</div>{result.hint && <div>{t(result.hint)}</div>}</div>
            )}
            <div className="acts wide">
              {id && <button type="button" className="btn bad" style={{ marginRight: "auto" }} onClick={() => askDelete(id)}>{t("Delete connection")}</button>}
              <button type="button" className="btn" onClick={() => show({ name: "workspace" })}>{t("Cancel")}</button>
              <button type="button" className="btn" onClick={(e) => e.currentTarget.form!.reportValidity() && void submit(false)}>{t("Test connection")}</button>
              <button type="submit" className="btn pri">{t(id ? "Save changes" : "Save and connect")}</button>
            </div>
          </form>
        </section>
      </div>
      {busy && (
        <div className="veil wait">
          <div className="dlg" role="status" style={{ alignItems: "center", textAlign: "center", width: 300 }}>
            <img src={walker(theme)} alt="" style={{ height: 56, imageRendering: "pixelated" }} />
            <b>{busy}</b>
            <button className="btn bad" onClick={() => { attempt.current++; setBusy(""); }}>{t("Cancel")}</button>
          </div>
        </div>
      )}
    </main>
  );
}
