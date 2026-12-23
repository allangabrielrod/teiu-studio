import { useMemo, useState } from "react";
import { useActive, useApp, useT, type Explain } from "../../app/store";
import { ConfirmDialog } from "../results/ConfirmDialog";
import { Failure, Waiting } from "../results/ResultsPanel";
import { parsePlan, suggestIndex } from "./plan";

export function PlanScreen() {
  const t = useT();
  const active = useActive();
  const { tabs, tabId, selection, connected, connecting, show, open, explain, declineExplain } = useApp();
  const stored = useApp((s) => s.plans[s.tabId]);
  const tab = tabs.find((x) => x.id === tabId)!;
  const sql = selection || tab.sql;
  // A plan of another query or connection is not this query's plan.
  const plan = stored && stored.connectionId === active?.id && stored.sql === sql ? stored : undefined;
  const parsed = useMemo(() => (plan?.status === "done" ? parsePlan(plan.plan) : null), [plan]);
  const isConnected = !!(active && connected[active.id]);

  return (
    <main className="main">
      <section className="panel" style={{ flex: "none" }}>
        <div className="bar">
          <b>{t("Query plan · {0}", tab.label)}</b>
          {parsed && <span className="chip sp">{t("{0} ms total", parsed.totalMs.toFixed(1))}</span>}
          <button className={`btn ${parsed ? "" : "sp"}`} onClick={() => show({ name: "workspace" })}>{t("Back to query")}</button>
          <button className="btn pri" disabled={!isConnected || !sql.trim() || plan?.status === "running"} onClick={() => void explain(sql)}>
            {t("Run EXPLAIN ANALYZE")}
          </button>
        </div>
      </section>
      {parsed ? (
        <Steps key={plan!.seq} plan={parsed} />
      ) : (
        <section className="panel" style={{ flex: 1 }}>
          {!active || !isConnected ? (
            connecting && connecting === active?.id ? (
              <Waiting label={t("Connecting…")} />
            ) : (
              <div className="state">
                {active && <button className="btn pri" onClick={() => void open(active.id)}>{t("Connect")}</button>}
                <span className="mu">{t("Not connected")}</span>
              </div>
            )
          ) : (
            <Pending plan={plan} sql={sql} />
          )}
        </section>
      )}
      {plan?.status === "confirm" && (
        <ConfirmDialog sql={plan.sql} risks={plan.risks!} note={t("The statement runs to be measured, and its changes are rolled back.")} onConfirm={() => void explain(plan.sql, true)} onCancel={declineExplain} />
      )}
    </main>
  );
}

/** Everything shown before there is a plan. */
function Pending({ plan, sql }: { plan: Explain | undefined; sql: string }) {
  const t = useT();
  const cancel = useApp((s) => s.cancelExplain);
  if (plan?.status === "running") {
    return (
      <Waiting label={t("Running query…")}>
        <button className="btn bad" onClick={() => void cancel()}>{t("Cancel query")}</button>
      </Waiting>
    );
  }
  if (plan?.status === "failed") return <Failure error={plan.error!} />;
  return (
    <div className="state">
      {plan && <b>{t("Nothing was run.")}</b>}
      {sql.trim() ? (
        <>
          <pre className="mono" style={{ margin: 0, maxWidth: "100%", maxHeight: 200, overflow: "auto", textAlign: "left", border: "1px solid var(--border)", borderRadius: 8, padding: "8px 14px" }}>{sql}</pre>
          <span className="mu">{t("EXPLAIN ANALYZE executes the statement: a write really changes your data.")}</span>
        </>
      ) : (
        <span className="mu">{t("Write a query in the editor to see its plan.")}</span>
      )}
    </div>
  );
}

function Steps({ plan }: { plan: ReturnType<typeof parsePlan> }) {
  const t = useT();
  const copy = useApp((s) => s.copyToEditor);
  const [selected, setSelected] = useState(() => plan.steps.reduce((worst, step, i) => (step.ms > plan.steps[worst].ms ? i : worst), 0));
  const step = plan.steps[selected];
  const suggestion = suggestIndex(step.node);
  return (
    <div style={{ display: "flex", gap: 10, flex: 1, minHeight: 0 }}>
      <section className="panel" style={{ flex: 1, padding: 12, gap: 8, overflow: "auto" }}>
        {plan.steps.map((x, i) => (
          <button
            key={i}
            aria-pressed={i === selected}
            onClick={() => setSelected(i)}
            style={{ flex: "none", marginLeft: x.depth * 28, minHeight: 64, textAlign: "left", border: `2px solid var(${i === selected ? "--accent" : "--border"})`, borderRadius: 8, background: "var(--bg)", color: "var(--text)", font: "inherit", padding: "8px 12px", display: "flex", flexDirection: "column", gap: 6 }}
          >
            <span style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
              <span style={{ minWidth: 0, overflow: "hidden", whiteSpace: "nowrap", textOverflow: "ellipsis" }} title={x.info}>
                <b>{x.name}</b> <span className="mu">{x.info}</span>
              </span>
              <span className="mono" style={{ whiteSpace: "nowrap" }}>{x.ms.toFixed(1)} ms · {x.share}%</span>
            </span>
            <span className="meter" style={{ display: "block" }}><i style={{ width: `${x.share}%` }} /></span>
          </button>
        ))}
      </section>
      <section className="panel" style={{ width: 300, padding: 16, gap: 12, overflow: "auto" }}>
        <div className="cap" style={{ padding: 0 }}>{t("Selected step")}</div>
        <b style={{ fontSize: 17 }}>{step.name}</b>
        <div>{t(step.note)}</div>
        {step.info && <div className="mono" style={{ overflowWrap: "anywhere" }}>{step.info}</div>}
        <div className="mu">{t("Share of time: {0}", `${step.share}%`)}</div>
        {suggestion && (
          <>
            <div className="cap" style={{ padding: "16px 0 0" }}>{t("Suggestion")}</div>
            <pre className="mono" style={{ margin: 0, padding: 10, background: "var(--bg)", borderRadius: 6, whiteSpace: "pre-wrap" }}>{suggestion}</pre>
            <button className="btn" style={{ flex: "none" }} onClick={() => copy(suggestion)}>{t("Copy to editor")}</button>
            <div className="mu">{t("Check it on a copy of your data before using it.")}</div>
          </>
        )}
      </section>
    </div>
  );
}
