import { useEffect, useRef, useState } from "react";
import { errorDetail, errorMessage } from "../../app/errors";
import { useActive, useApp, useT } from "../../app/store";
import { Code } from "../code/Code";
import { TableBanner } from "../table/TableBanner";
import { diff } from "./model";
import { emptyUsers, targetKey, useUsers, type Target } from "./store";

export function ReviewPanel({ target }: { target: Target }) {
  const t = useT();
  const active = useActive();
  const writable = useApp((s) => !!s.writable[target.connectionId]);
  const { review, applying, applyError, data, schemas, drafts } = useUsers((s) => s.targets[targetKey(target)]) ?? emptyUsers;
  const { closeReview, apply, load } = useUsers();
  const [tab, setTab] = useState<"diff" | "sql">("diff");
  const panel = useRef<HTMLElement>(null);
  const keep = useRef<HTMLButtonElement>(null);

  // The review covers the screen: what is under it must not take the keyboard.
  useEffect(() => {
    const covered = [...(panel.current?.parentElement?.children ?? [])].filter((node) => node !== panel.current);
    covered.forEach((node) => node.setAttribute("inert", ""));
    keep.current?.focus();
    return () => covered.forEach((node) => node.removeAttribute("inert"));
  }, []);

  if (!review || !active || !data) return null;

  // An edit closes the review, so these are the edits its statements were written from.
  const roles = diff(data, schemas, drafts);
  const total = (sign: "+" | "−") => roles.reduce((sum, r) => sum + r.lines.filter((l) => l.sign === sign).length, 0);
  const blocked = active.readOnly || (active.environment === "production" && !writable);
  const confirm = async () => {
    if (!(await apply(target))) return;
    useApp.getState().historyChanged();
    useApp.getState().refresh(target.connectionId);
    useApp.getState().notify("Changes applied");
  };
  const tabButton = (id: typeof tab, label: string) => (
    <button className={`tab ${tab === id ? "on" : ""}`} aria-pressed={tab === id} onClick={() => setTab(id)}>{label}</button>
  );

  return (
    <section className="gd" aria-label={t("Review changes")} ref={panel}>
      <div className="bar wrap">
        <b>{t("Review changes")}</b>
        <span className="gplus mono">+{total("+")}</span>
        <span className="gminus mono">−{total("−")}</span>
        <button ref={keep} className="btn sp" disabled={applying} onClick={() => closeReview(target)}>{t("Keep editing")}</button>
        <button className="btn pri" disabled={applying || blocked || !review.token} onClick={() => void confirm()}>
          {applying && <span className="spin small" />}
          {t("Apply to {0}", target.database)}
        </button>
      </div>
      <TableBanner connectionId={target.connectionId} />
      {applyError && (
        <div className="note-line">
          <div className="err" role="alert">
            {/* A connection lost at COMMIT leaves the outcome unknown. */}
            {applyError.kind !== "connection" && <b>{t("Nothing was applied. Your edits are kept.")}</b>}
            <div className="mono">{errorMessage(t, applyError)}</div>
            {applyError.detail && <div className="mono">{errorDetail(t, applyError)}</div>}
            {applyError.hint && <div>{t(applyError.hint)}</div>}
            <button className="btn" disabled={applying} onClick={() => void load(target)}>{t("Reload")}</button>
          </div>
        </div>
      )}
      <div className="bar tabbar">
        {tabButton("diff", t("Diff"))}
        {tabButton("sql", "SQL")}
      </div>
      {tab === "diff" ? (
        <div className="gbody">
          {roles.map((r) => (
            <div key={r.name} className="gfile">
              <div className="ghead">
                <span className={`gbadge ${r.created ? "add" : ""}`} aria-hidden="true">{r.created ? "A" : "M"}</span>
                <span className="mono">{r.name}</span>
                <span className="mu">{t(r.created ? (r.group ? "New group" : "New user") : r.group ? "Modified group" : "Modified user")}</span>
              </div>
              <div className="glines mono">
                {r.lines.map((line, i) => (
                  <div key={i} className={`gl ${line.sign === "+" ? "add" : "del"}`}>
                    <span className="gsg">{line.sign}</span>
                    <span className="gtx">{line.text}</span>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="gbody">
          <div className="gsql mono">
            {["BEGIN;", ...review.statements, "COMMIT;"].map((sql, i) => (
              <div key={i} className="sl"><span><Code code={sql} engine="postgres" /></span></div>
            ))}
          </div>
        </div>
      )}
    </section>
  );
}
