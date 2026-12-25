import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { useApp, useT } from "../../app/store";
import { mcp, type McpApproval, type McpTool } from "../../ipc";
import { Code } from "../code/Code";
import { visible } from "./visible";

/** How long "Allow once" stays off after a request appears, so a click meant for what was there before approves nothing. */
export const ARM_DELAY = 1000;

const titles: Record<McpTool, string> = {
  describe_schema: "{0} wants to read the schema",
  sample_rows: "{0} wants to read data",
  er_diagram: "{0} wants to read the schema",
  run_read: "{0} wants to read data",
  run_write: "{0} wants to change data",
  saved_queries: "{0} wants to read your saved queries",
  save_query: "{0} wants to save a query",
  history: "{0} wants to read your query history",
  explain: "{0} wants to explain a query",
  profile: "{0} wants to read performance figures",
  export: "{0} wants to export data",
  import: "{0} wants to change data",
  list_backups: "{0} wants to list your backups",
  backup: "{0} wants to back up a database",
  restore: "{0} wants to change data",
};

const changesData: McpTool[] = ["run_write", "import", "restore"];
const environments = { development: "Development", staging: "Staging", production: "Production" };

/** One listener at a time: stopping one denies what waits, so it must not overtake the next. */
let listening: Promise<unknown> = Promise.resolve();

/** The requests waiting for the user, the one that expires first at the front. */
function useRequests() {
  const [requests, setRequests] = useState<McpApproval[]>([]);
  useEffect(() => {
    // A request can be over before the list of those waiting arrives.
    const over = new Set<string>();
    const show = (request: McpApproval) => {
      if (over.has(request.id)) return;
      setRequests((all) => [...all.filter((r) => r.id !== request.id), request].sort((a, b) => a.expiresAt - b.expiresAt));
    };
    const close = (id: string) => {
      over.add(id);
      setRequests((all) => all.filter((r) => r.id !== id));
    };
    const started = listening
      .then(() => mcp.listenForApprovals(show, close))
      // Without a listener everything that asks is denied.
      .catch(() => undefined);
    listening = started;
    return () => {
      listening = started.then((stop) => stop?.()).catch(() => undefined);
    };
  }, []);
  const remove = (id: string) => setRequests((all) => all.filter((r) => r.id !== id));
  return { requests, remove };
}

/** Asks the user about what an assistant wants to do, one request at a time. */
export function ApprovalDialog() {
  const { requests, remove } = useRequests();
  const request = requests[0];
  const answered = useRef(new Set<string>());

  const answer = async (id: string, allow: boolean) => {
    if (answered.current.has(id)) return;
    answered.current.add(id);
    remove(id);
    const { notify } = useApp.getState();
    try {
      const waited = await mcp.answerApproval(id, allow);
      if (allow && !waited) notify("The request was no longer waiting, so it did not run.");
    } catch {
      // It may not have arrived; a refusal is tried, and the time limit denies it otherwise.
      if (allow) await mcp.answerApproval(id, false).catch(() => {});
      notify("Could not answer the request. Without an answer it is denied.");
    }
  };

  const id = request?.id;
  useEffect(() => {
    if (id) useApp.getState().setSearching(false);
  }, [id]);

  // Every waiting request is denied when its time ends, shown or not.
  useEffect(() => {
    if (requests.length === 0) return;
    const timer = setInterval(() => {
      for (const r of requests) if (Date.now() >= r.expiresAt) void answer(r.id, false);
    }, 250);
    return () => clearInterval(timer);
  });

  if (!request) return null;
  return <Ask key={request.id} request={request} waiting={requests.length - 1} answer={(allow) => void answer(request.id, allow && Date.now() < request.expiresAt)} />;
}

function Ask({ request, waiting, answer }: { request: McpApproval; waiting: number; answer(allow: boolean): void }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const left = () => Math.max(0, Math.ceil((request.expiresAt - Date.now()) / 1000));
  const [seconds, setSeconds] = useState(left);
  const [armed, setArmed] = useState(false);

  useLayoutEffect(() => {
    const element = dialog.current!;
    // Modal: what is behind cannot be clicked or typed in.
    element.showModal();
    // On the dialog itself, so no key presses a button by chance.
    element.focus();
    return () => element.close();
  }, []);

  useEffect(() => {
    const timer = setInterval(() => setSeconds(left()), 250);
    return () => clearInterval(timer);
  });

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    // Again when the window gets the focus: the click that brings it forward approves nothing.
    const arm = () => {
      clearTimeout(timer);
      setArmed(false);
      timer = setTimeout(() => setArmed(true), ARM_DELAY);
    };
    arm();
    window.addEventListener("focus", arm);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("focus", arm);
    };
  }, []);

  const onKeyDown = (e: KeyboardEvent) => {
    // Nothing behind the dialog hears the keys.
    e.stopPropagation();
    if (e.key === "Enter") e.preventDefault();
    if (e.key === "Escape") {
      e.preventDefault();
      answer(false);
    }
  };

  const title = t(titles[request.tool] ?? "{0} has a request", request.assistant);
  const lines = request.statement.split("\n").length;
  return (
    <dialog
      ref={dialog}
      className="veil approval"
      role="alertdialog"
      aria-label={title}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        answer(false);
      }}
    >
      <div className="dlg">
        <h2 className="logical">{visible(title)}</h2>
        <div>
          {t("Connection")}: <b className="logical">{visible(request.connection)}</b>
          {/* A MongoDB request names its own database. */}
          {request.engine !== "mongodb" && request.database && (
            <> · {t("Database")}: <b className="logical">{visible(request.database)}</b></>
          )}
          {" "}<span className={`chip ${request.environment === "production" ? "bad" : ""}`}>{t(environments[request.environment])}</span>
        </div>
        {request.rows !== null ? (
          <div>{t("Rows it would change: {0}", request.rows.toLocaleString(useApp.getState().language))}</div>
        ) : (
          changesData.includes(request.tool) && <div>{t("How many rows it would change is not known.")}</div>
        )}
        <pre className="mono logical" tabIndex={0} aria-label={t("Request")}>
          <Code code={request.statement} engine={request.engine} guarded show={visible} />
        </pre>
        <div className="mu">
          <span className="mono">{request.tool}</span> · {t("Lines: {0}", lines)}
          {waiting > 0 && ` · ${t("Requests waiting after this one: {0}", waiting)}`}
        </div>
        <div className="mu">{t("No answer in {0} s means deny.", seconds)}</div>
        <div className="acts">
          <button className="btn" onClick={() => answer(false)}>{t("Deny")}</button>
          <button className="btn pri" disabled={!armed} onClick={() => answer(true)}>{t("Allow once")}</button>
        </div>
      </div>
    </dialog>
  );
}
