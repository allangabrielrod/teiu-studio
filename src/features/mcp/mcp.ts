import { create } from "zustand";
import { useApp } from "../../app/store";
import { mcp, type Environment, type Engine, type McpAccess, type McpActivity, type McpGrant, type McpNewToken, type McpOverview, type McpTool, type McpToolInfo } from "../../ipc";

export const toolGroups: [string, [McpTool, string][]][] = [
  ["Explore", [["describe_schema", "Describe tables"], ["sample_rows", "Preview rows"], ["er_diagram", "ER diagram"]]],
  ["Query", [["run_read", "Run read query"], ["run_write", "Run write query"], ["saved_queries", "Use saved queries"], ["save_query", "Save a query"], ["history", "Query history"]]],
  ["Performance", [["explain", "Explain a plan"], ["profile", "Profiler"]]],
  ["Move data", [["export", "Export results"], ["import", "Import a file"]]],
  ["Backup and restore", [["list_backups", "List backups"], ["backup", "Create backup"], ["restore", "Restore backup"]]],
];

/** What an assistant has on a connection it was never given. */
export const noGrant: McpGrant = {
  allowed: false,
  productionWrites: false,
  tools: {},
  limits: { destructive: "block", rows: 100, timeoutSeconds: 30, hiddenColumns: [] },
};

/** The access a tool has on a connection, as the backend would give it were the connection allowed. */
export function accessOf(grant: McpGrant, info: McpToolInfo, engine: Engine, environment: Environment): McpAccess {
  if (!info.engines.includes(engine)) return "off";
  if (info.changesData && environment === "production" && !grant.productionWrites) return "off";
  return grant.tools[info.tool] ?? "off";
}

/** Whether the interface may offer this level of a tool on a connection. */
export function offers(access: McpAccess, info: McpToolInfo, engine: Engine) {
  return access === "off" || (info.available && info.engines.includes(engine));
}

/** The grant as it really stands: what production withholds until confirmed is not carried into an edit. */
export function standing(grant: McpGrant, tools: McpToolInfo[], environment: Environment): McpGrant {
  if (environment !== "production" || grant.productionWrites) return grant;
  const withheld = tools.filter((tool) => tool.changesData).map((tool) => [tool.tool, "off"] as const);
  const { destructive } = grant.limits;
  return {
    ...grant,
    tools: { ...grant.tools, ...Object.fromEntries(withheld) },
    limits: { ...grant.limits, destructive: destructive === "allow" ? "ask" : destructive },
  };
}

const rank: Record<McpAccess, number> = { off: 0, ask: 1, allow: 2 };

/**
 * Whether going from one grant to another lets an assistant do more to production:
 * write for the first time, write without asking, or remove without asking.
 */
export function needsConfirmation(before: McpGrant, after: McpGrant, tools: McpToolInfo[], environment: Environment) {
  if (environment !== "production") return false;
  if (after.limits.destructive === "allow" && before.limits.destructive !== "allow") return true;
  return tools.some((tool) => {
    if (!tool.changesData) return false;
    const to = after.tools[tool.tool] ?? "off";
    if (rank[to] <= rank[before.tools[tool.tool] ?? "off"]) return false;
    return to === "allow" || !before.productionWrites;
  });
}

interface McpStore {
  overview: McpOverview | null;
  activity: McpActivity[];
  load(): Promise<void>;
  loadActivity(): Promise<void>;
  setEnabled(enabled: boolean): Promise<void>;
  /** Resolves with `false` when it was not saved. */
  saveGrant(assistantId: string, connectionId: string, change: (grant: McpGrant) => McpGrant): Promise<boolean>;
  /** Both reject with the backend's error. The token in the result is not kept here. */
  createAssistant(name: string): Promise<McpNewToken>;
  rotateToken(id: string): Promise<McpNewToken>;
  deleteAssistant(id: string): Promise<void>;
  revoke(id: string): Promise<void>;
}

const report = (error: unknown) => useApp.getState().notifyError(error);

export const useMcp = create<McpStore>()((set, get) => {
  const setGrantOf = (assistantId: string, connectionId: string, grant: McpGrant) =>
    set(({ overview }) => overview ? {
      overview: {
        ...overview,
        assistants: overview.assistants.map((a) => (a.id === assistantId ? { ...a, grants: { ...a.grants, [connectionId]: grant } } : a)),
      },
    } : {});

  /** Makes a change and reads the result back, telling the user when it fails. */
  const change = async (action: () => Promise<unknown>) => {
    let done = true;
    try {
      await action();
    } catch (error) {
      done = false;
      report(error);
    }
    await get().load();
    return done;
  };

  return {
    overview: null,
    activity: [],
    async load() {
      try {
        set({ overview: await mcp.state() });
      } catch (error) {
        report(error);
      }
    },
    async loadActivity() {
      try {
        set({ activity: await mcp.activity() });
      } catch (error) {
        report(error);
      }
    },
    async setEnabled(enabled) {
      await change(() => mcp.setEnabled(enabled));
    },
    async saveGrant(assistantId, connectionId, edit) {
      const assistant = get().overview?.assistants.find((a) => a.id === assistantId);
      if (!assistant) return false;
      const next = edit(assistant.grants[connectionId] ?? noGrant);
      // Shown at once, so that a second change starts from this one.
      setGrantOf(assistantId, connectionId, next);
      try {
        const saved = await mcp.setGrant(assistantId, connectionId, next);
        const shown = get().overview?.assistants.find((a) => a.id === assistantId)?.grants[connectionId];
        if (shown === next) setGrantOf(assistantId, connectionId, saved);
        return true;
      } catch (error) {
        report(error);
        await get().load();
        return false;
      }
    },
    async createAssistant(name) {
      const created = await mcp.createAssistant(name);
      await get().load();
      return created;
    },
    async rotateToken(id) {
      return mcp.rotateToken(id);
    },
    async deleteAssistant(id) {
      await change(() => mcp.deleteAssistant(id));
    },
    async revoke(id) {
      const name = get().overview?.assistants.find((a) => a.id === id)?.name ?? "";
      if (await change(() => mcp.revokeAssistant(id))) useApp.getState().notify("{0} can no longer reach any database.", name);
    },
  };
});
