import { useEffect, useState } from "react";
import { engineOf } from "../../app/engines";
import { useApp, useT } from "../../app/store";
import type { McpActivity, McpAssistant, McpNewToken, McpOverview, Profile } from "../../ipc";
import { formatWhen } from "../history/history";
import { AddAssistant, Confirm, NewConfig } from "./Dialogs";
import { accessOf, noGrant, useMcp } from "./mcp";
import { environments, Permissions } from "./Permissions";

/** How an assistant starts the server: the copied one has the app's path and a token. */
const snippet = '"teiu": { "command": "…", "args": ["mcp"] }';
/** Assistants ask through a process of their own, so the log is read again. */
const REFRESH_MS = 3000;
const outcomes = { done: "done", denied: "denied", refused: "refused", failed: "failed" };

/** How many tools an assistant can use on a connection; `null` when it is denied. */
function toolsOn(overview: McpOverview, assistant: McpAssistant, connection: Profile) {
  const grant = assistant.grants[connection.id] ?? noGrant;
  if (!grant.allowed) return null;
  const { id } = engineOf(connection);
  return overview.tools.filter((info) => accessOf(grant, info, id, connection.environment) !== "off").length;
}

type Dialog = { name: "add" } | { name: "renew" | "delete"; assistant: McpAssistant } | { name: "config"; created: McpNewToken };

export function McpScreen() {
  const t = useT();
  const connections = useApp((s) => s.connections);
  const activeId = useApp((s) => s.activeId);
  const overview = useMcp((s) => s.overview);
  const activity = useMcp((s) => s.activity);
  const [pickedAssistant, setAssistant] = useState<string | null>(null);
  const [pickedConnection, setConnection] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Dialog | null>(null);

  useEffect(() => {
    const { load, loadActivity } = useMcp.getState();
    void load();
    void loadActivity();
    const timer = setInterval(() => void loadActivity(), REFRESH_MS);
    return () => clearInterval(timer);
  }, []);

  if (!overview) return <main className="main" />;

  const { enabled, assistants } = overview;
  const assistant = assistants.find((a) => a.id === pickedAssistant) ?? assistants[0];
  const connection = connections.find((c) => c.id === (pickedConnection ?? activeId)) ?? connections[0];
  const close = () => setDialog(null);

  const reach = (a: McpAssistant) => {
    const count = connections.filter((c) => toolsOn(overview, a, c)).length;
    return count === 0 ? t("No access") : count === 1 ? t("1 database") : t("{0} databases", count);
  };

  const renew = async (id: string) => {
    close();
    try {
      setDialog({ name: "config", created: await useMcp.getState().rotateToken(id) });
    } catch (error) {
      useApp.getState().notifyError(error);
    }
  };

  return (
    <main className="main">
      <section className="panel srv">
        <button className="sw" role="switch" aria-checked={enabled} aria-label={t("MCP server")} onClick={() => void useMcp.getState().setEnabled(!enabled)}><i /></button>
        <div>
          <b style={{ fontSize: 15 }}>{t(enabled ? "MCP server is on" : "MCP server is off")}</b>
          <div className="mu">{t(enabled ? "Assistants on this computer can ask. Teiú Studio decides." : "No assistant can reach your databases.")}</div>
        </div>
        <code className="mono command">{snippet}</code>
        <button className="btn" onClick={() => setDialog(assistant ? { name: "renew", assistant } : { name: "add" })}>{t("Copy config")}</button>
      </section>
      <div style={{ flex: 1, minHeight: 0, display: "flex", gap: 10 }}>
        <section className="panel column" aria-label={t("Assistants")}>
          <div className="cap">{t("Assistants")}</div>
          <div className="list">
            {assistants.map((a) => (
              <button key={a.id} className="cli" aria-pressed={a.id === assistant?.id} onClick={() => setAssistant(a.id)}>
                <b>{a.name}</b>
                <span>{reach(a)}</span>
              </button>
            ))}
          </div>
          <button className="btn" style={{ justifyContent: "center" }} onClick={() => setDialog({ name: "add" })}>{t("Add assistant")}</button>
        </section>
        <section className="panel column" aria-label={t("Databases")}>
          <div className="cap">{t("Databases")}</div>
          <div className="list">
            {connections.map((c) => {
              const count = assistant ? toolsOn(overview, assistant, c) : null;
              const allowed = count !== null;
              return (
                <div key={c.id} className={c.id === connection?.id ? "dbrow on" : "dbrow"}>
                  <button className="cli" aria-pressed={c.id === connection?.id} onClick={() => setConnection(c.id)}>
                    <b>{c.name}</b>
                    <span>{engineOf(c).name}{c.environment === "production" && ` · ${t(environments[c.environment])}`}</span>
                    {assistant && <span>{count === null ? t("Denied") : count === 0 ? t("No tools") : count === 1 ? t("1 tool") : t("{0} tools", count)}</span>}
                  </button>
                  <button
                    className="sw sm"
                    role="switch"
                    aria-checked={allowed}
                    aria-label={t("Allow {0}", c.name)}
                    title={t(allowed ? "Deny {0}" : "Allow {0}", c.name)}
                    disabled={!assistant}
                    onClick={() => {
                      setConnection(c.id);
                      void useMcp.getState().saveGrant(assistant!.id, c.id, (g) => ({ ...g, allowed: !allowed }));
                    }}
                  >
                    <i />
                  </button>
                </div>
              );
            })}
          </div>
        </section>
        {assistant && connection ? (
          <Permissions
            overview={overview}
            assistant={assistant}
            connection={connection}
            actions={
              <>
                <button className="btn bad sp" onClick={() => setDialog({ name: "delete", assistant })}>{t("Delete assistant")}</button>
                <button className="btn bad" onClick={() => void useMcp.getState().revoke(assistant.id)}>{t("Revoke on all databases")}</button>
              </>
            }
          />
        ) : (
          <section className="panel" style={{ flex: 1 }}>
            <div className="state">
              <span className="mu">{t(assistant ? "Add a connection to choose what the assistant can do on it." : "Add an assistant to choose what it can do.")}</span>
              {assistant && <button className="btn bad" onClick={() => setDialog({ name: "delete", assistant })}>{t("Delete assistant")}</button>}
            </div>
          </section>
        )}
      </div>
      <Activity entries={activity} />
      {dialog?.name === "add" && (
        <AddAssistant
          onClose={close}
          onAdded={(created) => {
            setAssistant(created.assistant.id);
            setDialog({ name: "config", created });
          }}
        />
      )}
      {dialog?.name === "config" && <NewConfig created={dialog.created} onClose={close} />}
      {dialog?.name === "renew" && (
        <Confirm
          title={t("New token for {0}?", dialog.assistant.name)}
          text={t("A configuration holds a token that is shown only once. To copy it again a new token is made, and the one in use stops working.")}
          action={t("Make a new token")}
          onConfirm={() => void renew(dialog.assistant.id)}
          onClose={close}
        />
      )}
      {dialog?.name === "delete" && (
        <Confirm
          title={t("Delete {0}?", dialog.assistant.name)}
          text={t("Its token stops working and it loses access to every database.")}
          action={t("Delete assistant")}
          danger
          onConfirm={() => {
            close();
            void useMcp.getState().deleteAssistant(dialog.assistant.id);
          }}
          onClose={close}
        />
      )}
    </main>
  );
}

function Activity({ entries }: { entries: McpActivity[] }) {
  const t = useT();
  const language = useApp((s) => s.language);
  return (
    <section className="panel" style={{ height: 180, flex: "none" }} aria-label={t("Activity")}>
      <div className="bar">
        <b>{t("Activity")}</b>
        {entries.length === 0 && <span className="mu">{t("No requests yet")}</span>}
      </div>
      <div style={{ overflow: "auto" }}>
        <table>
          <thead>
            <tr><th>{t("time")}</th><th>{t("assistant")}</th><th>{t("connection")}</th><th>{t("request")}</th><th>{t("result")}</th></tr>
          </thead>
          <tbody>
            {entries.map((entry, i) => {
              const request = entry.request ? `${entry.tool} · ${entry.request}` : entry.tool;
              return (
                <tr key={entries.length - i}>
                  <td>{formatWhen(entry.at, Date.now(), language, t("yesterday"))}</td>
                  <td>{entry.assistant}</td>
                  <td>{entry.connection}</td>
                  <td className="request" title={request}>{request}</td>
                  <td><span className={entry.outcome === "done" ? "chip on" : "chip bad"} title={entry.detail ?? undefined}>{t(outcomes[entry.outcome])}</span></td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}
