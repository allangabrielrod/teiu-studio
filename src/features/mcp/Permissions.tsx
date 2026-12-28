import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { engineOf } from "../../app/engines";
import { useApp, useT } from "../../app/store";
import { mcp, type McpAccess, type McpAssistant, type McpGrant, type McpLimits, type McpOverview, type McpPreset, type Profile } from "../../ipc";
import { ConfirmProduction } from "./Dialogs";
import { accessOf, needsConfirmation, noGrant, offers, standing, toolGroups, useMcp } from "./mcp";

export const environments = { development: "Development", staging: "Staging", production: "Production" };

const presetNames: [McpPreset, string][] = [["none", "None"], ["schema", "Schema"], ["read", "Read"], ["write", "Write"]];
const levels: [McpAccess, string][] = [["off", "Off"], ["ask", "Ask"], ["allow", "Allow"]];

type Presets = Partial<Record<McpPreset, Partial<Record<string, McpAccess>>>>;

/** What each preset sets on this connection. */
function usePresets(connection: Profile) {
  const [loaded, setLoaded] = useState<{ of: Profile; presets: Presets }>();
  useEffect(() => {
    let current = true;
    Promise.all(presetNames.map(async ([p]) => [p, await mcp.preset(connection.id, p)] as const)).then(
      (entries) => current && setLoaded({ of: connection, presets: Object.fromEntries(entries) }),
      (error) => current && useApp.getState().notifyError(error),
    );
    return () => { current = false; };
  }, [connection]);
  return loaded?.of === connection ? loaded.presets : {};
}

interface Props {
  overview: McpOverview;
  assistant: McpAssistant;
  connection: Profile;
  /** Buttons that act on the assistant, after the note. */
  actions: ReactNode;
}

/** What one assistant may do on one connection. */
export function Permissions({ overview, assistant, connection, actions }: Props) {
  const t = useT();
  const [view, setView] = useState<"tools" | "limits">("tools");
  const presets = usePresets(connection);
  const engine = engineOf(connection);
  const { environment } = connection;
  const grant = standing(assistant.grants[connection.id] ?? noGrant, overview.tools, environment);
  const [confirming, setConfirming] = useState<McpGrant | null>(null);
  const store = (edit: (grant: McpGrant) => McpGrant) => useMcp.getState().saveGrant(assistant.id, connection.id, edit);
  // What would let the assistant do more to production waits for the typed name.
  const save = (edit: (grant: McpGrant) => McpGrant) => {
    const after = edit(grant);
    if (!needsConfirmation(grant, after, overview.tools, environment)) return store((g) => edit(standing(g, overview.tools, environment)));
    setConfirming(after);
    return Promise.resolve(false);
  };
  const info = new Map(overview.tools.map((tool) => [tool.tool, tool]));
  const current = overview.tools.map((tool) => [tool.tool, accessOf(grant, tool, engine.id, environment)] as const);
  const later = overview.tools.some((tool) => !tool.available && tool.engines.includes(engine.id));
  const guard = overview.readGuards[engine.id];

  return (
    <section className="panel permissions" style={{ flex: 1, minWidth: 0 }} aria-label={t("Permissions")}>
      <div className="bar wrap">
        <b>{connection.name}</b>
        <span className="mu">{engine.name}{environment === "production" && ` · ${t(environments[environment])}`}</span>
        <div className="seg sp" role="group" aria-label={t("Preset for {0}", connection.name)}>
          {presetNames.map(([preset, name]) => {
            const tools = presets[preset];
            return (
              <button key={preset} disabled={!tools} aria-pressed={!!tools && current.every(([tool, access]) => access === (tools[tool] ?? "off"))} onClick={() => void save((g) => ({ ...g, tools: tools! }))}>
                {t(name)}
              </button>
            );
          })}
        </div>
        <div className="seg" role="group" aria-label={t("Permission view")}>
          <button aria-pressed={view === "tools"} onClick={() => setView("tools")}>{t("Tools")}</button>
          <button aria-pressed={view === "limits"} onClick={() => setView("limits")}>{t("Limits")}</button>
        </div>
      </div>
      {!grant.allowed && (
        <div className="deny">
          <b>{t("Denied")}</b>
          <span>{t("Turn on {0} to apply the choices below.", connection.name)}</span>
          <button className="btn pri sp" onClick={() => void save((g) => ({ ...g, allowed: true }))}>{t("Turn on")}</button>
        </div>
      )}
      {(guard === "app" || guard === "depends") && (
        <div className="advice" role="note">
          {guard === "app"
            ? t("{0} has no read-only session: only the app's checks keep a read from writing. Use a database user that cannot write.", engine.name)
            : t("Oracle has read-only sessions from version 23. Before it, only the app's checks keep a read from writing: use a database user that cannot write.")}
        </div>
      )}
      <div className="perm-scroll">
        {view === "tools" ? (
          <div className="tools">
            {[toolGroups.slice(0, 2), toolGroups.slice(2)].map((column, i) => (
              <div key={i}>
                {column.map(([group, tools]) => (
                  <div key={group}>
                    <div className="cap">{t(group)}</div>
                    {tools.map(([tool, name]) => {
                      const about = info.get(tool);
                      if (!about) return null;
                      const access = accessOf(grant, about, engine.id, environment);
                      return (
                        <div key={tool} className="tool" title={about.available ? undefined : t("Not available yet")}>
                          <b className={about.available ? undefined : "mu"}>{t(name)}</b>
                          <code className="mono mu">{tool}</code>
                          <div className="seg" role="group" aria-label={t(name)}>
                            {levels.map(([level, label]) => (
                              <button key={level} aria-pressed={access === level} disabled={!offers(level, about, engine.id)} onClick={() => void save((g) => ({ ...g, tools: { ...g.tools, [tool]: level } }))}>
                                {t(label)}
                              </button>
                            ))}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                ))}
              </div>
            ))}
          </div>
        ) : (
          <Limits
            key={`${assistant.id} ${connection.id}`}
            limits={grant.limits}
            // Deleting means nothing where no tool that changes data exists.
            canRemove={overview.tools.some((tool) => tool.changesData && tool.available)}
            save={(edit) => save((g) => ({ ...g, limits: edit(g.limits) }))}
          />
        )}
      </div>
      <div className="mu foot">
        <span>
          {grant.allowed
            ? t("Applies to {0} on {1} only. Passwords and connection settings are never exposed.", assistant.name, connection.name)
            : t("{0} is denied to {1}. Nothing here applies until you turn it on.", connection.name, assistant.name)}
          {view === "tools" && later && ` ${t("Greyed tools are not available yet.")}`}
        </span>
        {actions}
      </div>
      {confirming && (
        <ConfirmProduction
          assistant={assistant.name}
          connection={connection.name}
          writes={overview.tools.some((tool) => tool.changesData && confirming.tools[tool.tool] === "allow")}
          removes={confirming.limits.destructive === "allow"}
          onClose={() => setConfirming(null)}
          onConfirm={() => {
            void store(() => ({ ...confirming, productionWrites: true }));
            setConfirming(null);
          }}
        />
      )}
    </section>
  );
}

function Limits({ limits, canRemove, save }: { limits: McpLimits; canRemove: boolean; save(edit: (limits: McpLimits) => McpLimits): Promise<boolean> }) {
  const t = useT();
  const [column, setColumn] = useState("");

  const rule = <K extends "destructive" | "rows" | "timeoutSeconds">(name: string, key: K, options: [McpLimits[K], string][], disabled: McpLimits[K][] = []) => (
    <div className="rule">
      <b>{name}</b>
      <div className="seg" role="group" aria-label={name}>
        {options.map(([value, label]) => (
          <button key={label} aria-pressed={limits[key] === value} disabled={disabled.includes(value)} onClick={() => void save((l) => ({ ...l, [key]: value }))}>
            {label}
          </button>
        ))}
      </div>
    </div>
  );

  const hide = async (event: FormEvent) => {
    event.preventDefault();
    const typed = column.trim();
    if (typed && (await save((l) => ({ ...l, hiddenColumns: [...l.hiddenColumns, typed] })))) setColumn("");
  };

  return (
    <div style={{ maxWidth: 560 }}>
      {rule(t("DELETE, DROP and TRUNCATE"), "destructive", [["block", t("Block")], ["ask", t("Ask")], ["allow", t("Allow")]], canRemove ? [] : ["ask", "allow"])}
      {rule(t("Rows per result"), "rows", [[100, "100"], [500, "500"], [1000, "1000"], [null, t("Unlimited")]])}
      {rule(t("Query timeout"), "timeoutSeconds", [[10, "10 s"], [30, "30 s"], [60, "60 s"], [null, t("Unlimited")]])}
      <div className="rule" style={{ borderBottom: 0, flexWrap: "wrap" }}>
        <div>
          <b>{t("Hidden columns")}</b>
          <div className="mu">{t("Never sent to the assistant, exports included")}</div>
          <div className="mu">{t("Not covered: views and functions in the database that expose the data under another name, copies of it in other tables or keys, and text that holds it without naming the column.")}</div>
        </div>
        <div className="row" style={{ flexWrap: "wrap" }}>
          {limits.hiddenColumns.map((hidden) => (
            <span key={hidden} className="chip">
              {hidden}
              <button className="unhide" aria-label={t("Stop hiding {0}", hidden)} onClick={() => void save((l) => ({ ...l, hiddenColumns: l.hiddenColumns.filter((h) => h !== hidden) }))}>×</button>
            </span>
          ))}
        </div>
        <form onSubmit={hide} className="row" style={{ width: "100%" }}>
          <input aria-label={t("Column to hide")} placeholder={t("table.column or *.column")} value={column} onChange={(e) => setColumn(e.target.value)} />
          <button className="btn" disabled={!column.trim()}>{t("Hide column")}</button>
        </form>
      </div>
    </div>
  );
}
