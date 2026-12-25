import { useRef, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api, toDbError, type DbError, type Environment, type HostKey, type OracleOptions, type Profile, type RedisOptions, type SshMethod } from "../../ipc";
import { walker } from "../../theme";
import { cassandraHost, engineOf, engines, joinCassandraHost, switchEngine } from "../../app/engines";
import { ConnectionError } from "./ConnectionError";
import { sshDraft, tunnelSettings, typedSecret, type SshDraft } from "./tunnel";
import { Art } from "../../theme/Art";

const signIns: [SshMethod, string][] = [["key", "Private key"], ["agent", "SSH agent"], ["password", "Password"]];
const connectBy: [OracleOptions["connectBy"], string, string][] = [["service", "Service name", "Service name"], ["sid", "SID", "SID"], ["tns", "TNS", "TNS name or descriptor"]];
const roles: [OracleOptions["role"], string][] = [["default", "Default"], ["sysdba", "SYSDBA"], ["sysoper", "SYSOPER"]];
const redisModes: [RedisOptions["mode"], string][] = [["standalone", "Standalone"], ["sentinel", "Sentinel"], ["cluster", "Cluster"]];
const redisDefaults: RedisOptions = { mode: "standalone", master: "" };
const oracleDefaults: OracleOptions = { connectBy: "service", role: "default", wallet: "" };
const environments: [Environment, string][] = [["development", "Development"], ["staging", "Staging"], ["production", "Production"]];

const blank: Profile = { id: "", name: "", host: "localhost", port: 5432, database: "postgres", user: "", ssl: "prefer", environment: "development", readOnly: false };

type Result = { ok: true } | { ok: false; error: DbError; save: boolean } | null;

export function ConnectionForm({ id }: { id: string | null }) {
  const t = useT();
  const { connections, theme, show, saved, askDelete } = useApp();
  const [profile, setProfile] = useState<Profile>(() => connections.find((c) => c.id === id) ?? blank);
  const [port, setPort] = useState(String(profile.port));
  const [password, setPassword] = useState("");
  const [sshOn, setSshOn] = useState(() => !!profile.ssh);
  const [ssh, setSsh] = useState<SshDraft>(() => sshDraft(profile.ssh));
  const [passphrase, setPassphrase] = useState("");
  const [sshPassword, setSshPassword] = useState("");
  const [result, setResult] = useState<Result>(null);
  const [connectionString, setConnectionString] = useState("");
  /** Whether the saved secret is a connection string that is kept. */
  const [savedString, setSavedString] = useState(() => !!profile.mongo?.connectionString);
  const [busy, setBusy] = useState("");
  /** Raised by Cancel, so a late answer is ignored. */
  const attempt = useRef(0);

  const engine = engineOf(profile);
  const sqlServer = engine.id === "sqlserver";
  /** The secret that is stored is a connection string, not a password. */
  const hadString = !!connections.find((c) => c.id === id)?.mongo?.connectionString;
  const mongo = engine.id === "mongodb";
  const byString = mongo && (savedString || connectionString !== "");
  const oracle = engine.id === "oracle";
  const options = profile.oracle ?? oracleDefaults;
  const tns = oracle && options.connectBy === "tns";
  const setOracle = <K extends keyof OracleOptions>(key: K, value: OracleOptions[K]) => set("oracle", { ...options, [key]: value });
  const redis = engine.id === "redis";
  const redisOptions = profile.redis ?? redisDefaults;
  const sentinel = redis && redisOptions.mode === "sentinel";
  const cluster = redis && redisOptions.mode === "cluster";
  const setMode = (mode: RedisOptions["mode"]) => {
    set("redis", { mode, master: redisOptions.master || "mymaster" });
    // A Sentinel listens on a port of its own, and a cluster has only database 0.
    if (mode === "sentinel" && port === "6379") setPort("26379");
    if (mode !== "sentinel" && port === "26379") setPort("6379");
    if (mode === "cluster") set("database", "0");
  };
  // A named instance is stored as SQL Server writes it, `server\instance`.
  const [server, instance = ""] = sqlServer ? profile.host.split(/\\(.*)/) : [profile.host];
  const setServer = (name: string, instanceName: string) => set("host", instanceName ? `${name}\\${instanceName}` : name);

  const cassandra = engine.id === "cassandra";
  const [contacts, datacenter] = cassandra ? cassandraHost(profile.host) : ["", ""];

  const pickEngine = (next: (typeof engines)[number]) => {
    const moved = switchEngine(profile, port, next);
    setProfile(moved.profile);
    setPort(moved.port);
    setResult(null);
  };

  const separateFields = () => {
    setConnectionString("");
    setSavedString(false);
    setProfile((p) => ({ ...p, host: blank.host }));
    setResult(null);
  };

  const set = <K extends keyof Profile>(key: K, value: Profile[K]) => {
    setProfile((p) => ({ ...p, [key]: value }));
    setResult(null);
  };

  const setTunnel = <K extends keyof SshDraft>(key: K, value: SshDraft[K]) => {
    setSsh((s) => ({ ...s, [key]: value }));
    setResult(null);
  };

  /** The way of signing in that the saved connection has, whose secret is stored. */
  const stored = id ? connections.find((c) => c.id === id)?.ssh?.method : undefined;

  const chooseKeyFile = async () => {
    try {
      const path = await api.pickKeyFile();
      if (path) setTunnel("keyFile", path);
    } catch (error) {
      setResult({ ok: false, error: toDbError(error), save: false });
    }
  };

  const submit = async (save: boolean) => {
    const current = ++attempt.current;
    const value: Profile = { ...profile, name: profile.name.trim() || (redis ? profile.host : profile.database || cassandraHost(profile.host)[0]), port: Number(port), ssh: tunnelSettings(sshOn, ssh), oracle: oracle ? options : null };
    if (redis) value.redis = { mode: redisOptions.mode, master: sentinel ? redisOptions.master.trim() : "" };
    else delete value.redis;
    if (mongo) value.mongo = { replicaSet: byString ? "" : profile.mongo?.replicaSet ?? "", connectionString: byString };
    else delete value.mongo;
    // The string says these itself.
    if (byString) Object.assign(value, { user: "", ssl: "off" });
    // A connection string takes the place of the password.
    const secret = typedSecret(id, byString ? connectionString : password);
    const keySecret = sshOn && ssh.method === "key" ? typedSecret(id, passphrase) : null;
    const loginSecret = sshOn && ssh.method === "password" ? typedSecret(id, sshPassword) : null;
    setResult(null);
    setBusy(t(save ? "Connecting…" : "Testing the connection…"));
    try {
      await api.testConnection(value, secret, keySecret, loginSecret);
      if (current !== attempt.current) return;
      if (save) await saved(await api.saveConnection(value, secret, keySecret, loginSecret));
      else setResult({ ok: true });
    } catch (error) {
      if (current === attempt.current) setResult({ ok: false, error: toDbError(error), save });
    } finally {
      if (current === attempt.current) setBusy("");
    }
  };

  const trust = async (hostKey: HostKey, save: boolean) => {
    try {
      await api.trustHostKey(hostKey);
    } catch (error) {
      setResult({ ok: false, error: toDbError(error), save });
      return;
    }
    await submit(save);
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
          {/* A saved connection keeps its engine. */}
          {engines.map((option) => (
            <button
              type="button"
              key={option.id}
              className="type-button"
              aria-pressed={option.id === engine.id}
              disabled={!option.supported || (!!id && option.id !== engine.id)}
              title={option.supported ? undefined : t("Not supported yet.")}
              onClick={() => pickEngine(option)}
            >
              <span className={`ic srv db-${option.badge}`} aria-hidden="true" />
              {option.name}
            </button>
          ))}
        </section>
        <section className="panel" style={{ flex: 1 }}>
          <div className="bar"><b>{engine.name}</b></div>
          <form className="form-grid" onSubmit={(e) => { e.preventDefault(); void submit(true); }}>
            {text("Connection name", profile.name, (v) => set("name", v), { placeholder: redis ? profile.host : profile.database || contacts, autoFocus: true })}
            {mongo && (
              <div className="wide">
                {text("Connection string (optional)", connectionString, (v) => { setConnectionString(v); setResult(null); }, { type: "password", placeholder: savedString ? t("Saved. Leave blank to keep it") : "mongodb://" })}
              </div>
            )}
            {byString && <div className="mu wide">{t("The connection string is saved like a password, in your system's password store. It is used instead of the host, user and TLS fields.")}</div>}
            {savedString && <div className="wide"><button type="button" className="btn" onClick={separateFields}>{t("Use separate fields instead")}</button></div>}
            {!byString && (<>
            {oracle && pills("Connect by", connectBy.map(([value, label]) => [value, label]), options.connectBy, (v) => setOracle("connectBy", v))}
            {sqlServer && text("Server", server, (v) => setServer(v, instance), { required: true })}
            {cassandra && text("Contact points", contacts, (v) => set("host", joinCassandraHost(v, datacenter)), { required: true, placeholder: "db1.example.com, db2.example.com" })}
            {!sqlServer && !cassandra && !tns && text(sentinel ? "Sentinel host" : "Host", profile.host, (v) => set("host", v), { required: true })}
            {!tns && text("Port", port, setPort, { required: true, type: "number", min: 1, max: 65535 })}
            {sqlServer && text("Instance name", instance, (v) => setServer(server, v))}
            {cassandra && text("Local datacenter", datacenter, (v) => set("host", joinCassandraHost(contacts, v)))}
            {redis
              ? text("Database number", profile.database, (v) => set("database", v), { required: true, type: "number", min: 0, disabled: cluster })
              : cassandra
                ? text("Keyspace", profile.database, (v) => set("database", v))
                : mongo
                  ? text("Auth database", profile.database, (v) => set("database", v))
                  : text(oracle ? connectBy.find(([value]) => value === options.connectBy)![2] : "Database", profile.database, (v) => set("database", v), { required: true })}
            {oracle && text("Wallet folder", options.wallet, (v) => setOracle("wallet", v))}
            {mongo && text("Replica set", profile.mongo?.replicaSet ?? "", (v) => set("mongo", { replicaSet: v, connectionString: false }))}
            {text(redis ? "User (optional)" : "User", profile.user, (v) => set("user", v), { required: !redis && !mongo && !cassandra })}
            {text("Password", password, setPassword, { type: "password", placeholder: id && !hadString ? t("Saved. Leave blank to keep it") : "" })}
            {instance && <div className="mu wide">{t("The server is asked for the port of a named instance, so Port is not used.")}</div>}
            {sqlServer && (
              <div className="field wide">
                {t("Authentication")}
                <div style={{ display: "flex", gap: 6 }} role="group" aria-label={t("Authentication")}>
                  <button type="button" className="pill on" aria-pressed="true">{t("SQL Server")}</button>
                  {["Windows", "Microsoft Entra ID"].map((name) => (
                    <button type="button" key={name} className="pill" aria-pressed="false" disabled title={t("Not supported yet.")}>{t(name)}</button>
                  ))}
                </div>
              </div>
            )}
            {redis && pills("Mode", redisModes, redisOptions.mode, setMode)}
            {sentinel && text("Sentinel master name", redisOptions.master, (v) => set("redis", { ...redisOptions, master: v }), { required: true })}
            {sentinel && <div className="mu wide">{t("Several Sentinels can be written in the host, separated by commas. The password is the master's; a Sentinel that asks for one must take the same user and password.")}</div>}
            {cluster && <div className="mu wide">{t("Give any node, or several separated by commas. The other nodes are reached at the addresses the cluster announces.")}</div>}
            {sqlServer
              ? pills("Encryption", engine.sslModes, profile.ssl === "prefer" ? "require" : profile.ssl, (v) => set("ssl", v))
              : !tns && pills(mongo || redis || cassandra ? "TLS" : "SSL mode", engine.sslModes, profile.ssl, (v) => set("ssl", v))}
            {tns && <div className="mu wide">{t("The TNS name or descriptor gives the address and whether TLS is used. Names are looked up in tnsnames.ora, in the wallet folder or else in TNS_ADMIN.")}</div>}
            {oracle && profile.ssl !== "off" && !tns && <div className="mu wide">{t("The server's certificate is checked. A query cannot be cancelled over TLS, and an SSH tunnel cannot be used with it.")}</div>}
            {oracle && pills("Role", roles, options.role, (v) => setOracle("role", v))}
            {sqlServer && (profile.ssl === "prefer" || profile.ssl === "require") && (
              <label className="check wide">
                <input type="checkbox" checked={profile.ssl === "prefer"} onChange={(e) => set("ssl", e.target.checked ? "prefer" : "require")} />
                {t("Trust server certificate")}
              </label>
            )}
            {sqlServer && profile.ssl === "prefer" && <div className="mu wide">{t("The server's certificate is not checked. Use it only with a server you reach safely.")}</div>}
            {sqlServer && profile.ssl === "off" && <div className="mu wide">{t("Optional encrypts the sign-in only, unless the server requires more, and does not check the certificate.")}</div>}
            {mongo && profile.ssl !== "off" && <div className="mu wide">{t("The server's certificate is checked against public certificate authorities only.")}</div>}
            {cassandra && profile.ssl === "require" && <div className="mu wide">{t("The certificate is checked against the system's trusted authorities. It must name the address of its node or a contact point.")}</div>}
            {!sqlServer && !mongo && !redis && !cassandra && profile.ssl === "require" && <div className="mu wide">{t("Require does not check the server certificate. Use {0} to check it.", t(engine.sslModes.find(([mode]) => mode === "verify-full")?.[1] ?? "Verify full"))}</div>}
            {redis && profile.ssl === "require" && <div className="mu wide">{t("TLS checks the server certificate against the system's trusted authorities.")}</div>}
            </>)}
            {pills("Environment", environments, profile.environment, (v) => set("environment", v))}
            <label className="check wide">
              <input type="checkbox" checked={profile.readOnly} onChange={(e) => set("readOnly", e.target.checked)} />
              {t("Read-only connection")}
            </label>
            <label className="check wide">
              <input type="checkbox" checked={sshOn} onChange={(e) => { setSshOn(e.target.checked); setResult(null); }} />
              {t("Connect through an SSH tunnel")}
            </label>
            {sshOn && (
              <>
                {text("SSH host", ssh.host, (v) => setTunnel("host", v), { required: true, placeholder: "bastion.example.com" })}
                {text("SSH port", ssh.port, (v) => setTunnel("port", v), { required: true, type: "number", min: 1, max: 65535 })}
                {text("SSH user", ssh.user, (v) => setTunnel("user", v), { required: true })}
                {pills("Sign in with", signIns, ssh.method, (v) => setTunnel("method", v))}
                {ssh.method === "key" && (
                  <>
                    <div className="field">
                      <label htmlFor="ssh-key-file">{t("Private key file")}</label>
                      <div style={{ display: "flex", gap: 6 }}>
                        <input id="ssh-key-file" style={{ flex: 1, minWidth: 0 }} value={ssh.keyFile} onChange={(e) => setTunnel("keyFile", e.target.value)} required autoComplete="off" autoCapitalize="off" spellCheck={false} />
                        <button type="button" className="btn" onClick={() => void chooseKeyFile()}>{t("Choose a key file")}</button>
                      </div>
                    </div>
                    {text("Key passphrase", passphrase, setPassphrase, { type: "password", placeholder: stored === "key" ? t("Saved. Leave blank to keep it") : "" })}
                  </>
                )}
                {ssh.method === "password" && text("SSH password", sshPassword, setSshPassword, { type: "password", required: stored !== "password", placeholder: stored === "password" ? t("Saved. Leave blank to keep it") : "" })}
                {ssh.method === "agent" && <div className="mu wide">{t("The keys loaded in ssh-agent are used. No key or passphrase is stored.")}</div>}
                <div className="mu wide">{t("The host and port of the database are the ones the SSH server sees.")}</div>
                {(sentinel || cluster) && <div className="mu wide">{t("Every address the server announces must be reachable from the SSH server.")}</div>}
                {cassandra && <div className="mu wide">{t("Through a tunnel only the first contact point is used, and it passes every request to the other nodes. While connected, a local port open to other programs of this computer leads to it.")}</div>}
              </>
            )}
            <div className="mu wide">{t("Passwords are saved in your system's password store: Windows Credential Manager, macOS Keychain or the Linux keyring.")}</div>
            {result?.ok && <div role="status" className="ok wide">{t("Connection works.")}</div>}
            {result && !result.ok && (
              <div className="wide">
                <ConnectionError title={t("Could not connect.")} error={result.error} tunneled={sshOn} onTrust={(key) => void trust(key, result.save)} />
              </div>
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
            <Art svg={walker(theme)} height={56} />
            <b>{busy}</b>
            <button className="btn bad" onClick={() => { attempt.current++; setBusy(""); }}>{t("Cancel")}</button>
          </div>
        </div>
      )}
    </main>
  );
}
