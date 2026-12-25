import { useMemo } from "react";
import { engineOf } from "../../app/engines";
import { missingFeature } from "../../app/server";
import { useActive, useApp, useT, type Explain } from "../../app/store";
import type { Engine } from "../../ipc";
import { Code } from "../code/Code";
import { ConfirmDialog } from "../results/ConfirmDialog";
import { Failure, Running, Waiting } from "../results/ResultsPanel";
import { isCassandraTrace, parseCassandraTrace } from "./cassandraPlan";
import { isMysqlPlan, parseMysqlPlan } from "./mysqlPlan";
import { isOraclePlan, parseOraclePlan } from "./oraclePlan";
import { parsePlan, type Plan } from "./plan";
import { Steps } from "./Steps";
import { DocumentPlanScreen } from "./DocumentPlanScreen";
import { isSqlServerPlan, parseSqlServerPlan } from "./sqlserverPlan";

const sqlServerReason = "SQL Server measures only queries here. This plan is estimated, and the statement was not run.";
const reasons = {
  write: "MySQL measures only statements that read. This plan is estimated, and the statement was not run.",
  refused: "The statement writes while it runs, so it was not measured. This plan is estimated, and nothing was kept.",
};
const oracleReasons = {
  write: "Oracle measures only queries here. This plan is estimated, and the statement was not run.",
  refused: "The query may run code that writes, so it was not measured. This plan is estimated, and the query was not run.",
  privilege: "Your user cannot read V$SESSION and V$SQL_PLAN_STATISTICS_ALL, so the plan was not measured. This plan is estimated, and the query was not run.",
};

/** Why a plan is estimated, in the words of the engine. */
const reasonOf = (engine: string, estimated: NonNullable<Plan["estimated"]>) => {
  if (engine === "oracle") return oracleReasons[estimated];
  // Only Oracle asks for a privilege to measure.
  return engine === "sqlserver" ? sqlServerReason : reasons[estimated as keyof typeof reasons];
};

const confirmNotes: Partial<Record<string, string>> = {
  mysql: "MySQL only estimates the plan of a statement that writes: it is not run.",
  sqlserver: "SQL Server only estimates the plan of a statement that writes: it is not run.",
  oracle: "Oracle only estimates the plan of a statement that writes: it is not run.",
};

export function PlanScreen() {
  return engineOf(useActive()).documents ? <DocumentPlanScreen /> : <SqlPlanScreen />;
}

function SqlPlanScreen() {
  const t = useT();
  const active = useActive();
  const language = useApp((s) => s.language);
  const { tabs, tabId, selection, connected, connecting, show, open, explain, declineExplain } = useApp();
  const stored = useApp((s) => s.plans[s.tabId]);
  const server = useApp((s) => (active ? s.servers[active.id] : undefined));
  const noPlan = missingFeature(t, server, "plan");
  // None once every tab is closed.
  const tab = tabs.find((x) => x.id === tabId);
  const sql = selection || (tab?.sql ?? "");
  // A plan of another query or connection is not this query's plan.
  const plan = stored && stored.connectionId === active?.id && stored.sql === sql ? stored : undefined;
  const parsed = useMemo(() => (plan?.status !== "done" ? null : isMysqlPlan(plan.plan) ? parseMysqlPlan(plan.plan, t) : isSqlServerPlan(plan.plan) ? parseSqlServerPlan(plan.plan, t) : isOraclePlan(plan.plan) ? parseOraclePlan(plan.plan, t) : isCassandraTrace(plan.plan) ? parseCassandraTrace(plan.plan, t) : parsePlan(plan.plan, t)), [plan, language]);
  const engine = engineOf(active).id;
  const isConnected = !!(active && connected[active.id]);
  // Tracing runs the statement and nothing rolls it back, so only a query is traced.
  const untraceable = engine === "cassandra" && !/^(\s|--[^\n]*\n|\/\/[^\n]*\n|\/\*[\s\S]*?\*\/)*select\b/i.test(sql);

  return (
    <main className="main">
      <section className="panel" style={{ flex: "none" }}>
        <div className="bar">
          <b>{tab ? t("Query plan · {0}", tab.label) : t("Query planner")}</b>
          {parsed && <span className="chip sp">{parsed.estimated ? t("Estimated plan") : t("{0} ms total", parsed.totalMs.toFixed(1))}</span>}
          <button className={`btn ${parsed ? "" : "sp"}`} onClick={() => show({ name: "workspace" })}>{t("Back to query")}</button>
          <button className="btn pri" disabled={!isConnected || !!noPlan || !sql.trim() || untraceable || plan?.status === "running"} onClick={() => void explain(sql)}>
            {t(engine === "sqlserver" || engine === "oracle" ? "Show execution plan" : engine === "cassandra" ? "Run and trace" : "Run EXPLAIN ANALYZE")}
          </button>
        </div>
        {noPlan && <div className="mu panel-note">{noPlan}</div>}
        {parsed?.estimated && <div className="mu panel-note">{t(reasonOf(engine, parsed.estimated))}</div>}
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
            <Pending plan={plan} sql={sql} engine={engine} />
          )}
        </section>
      )}
      {plan?.status === "confirm" && (
        <ConfirmDialog sql={plan.sql} risks={plan.risks!} note={t(confirmNotes[engine] ?? "The statement runs to be measured, and its changes are rolled back.")} onConfirm={() => void explain(plan.sql, true)} onCancel={declineExplain} />
      )}
    </main>
  );
}

/** Everything shown before there is a plan. */
function Pending({ plan, sql, engine }: { plan: Explain | undefined; sql: string; engine: string }) {
  const t = useT();
  const cancel = useApp((s) => s.cancelExplain);
  if (plan?.status === "running") return <Running startedAt={plan.startedAt} onCancel={() => void cancel()} />;
  if (plan?.status === "failed") return <Failure error={plan.error!} />;
  return (
    <div className="state">
      {plan && <b>{t("Nothing was run.")}</b>}
      {sql.trim() ? (
        <>
          <pre className="mono sql-box"><Code code={sql} engine={engine as Engine} /></pre>
          <span className="mu">{t(engine === "postgres" ? "EXPLAIN ANALYZE executes the statement: a write really changes your data." : engine === "cassandra" ? "Cassandra has no query plan: the statement is run and its trace is shown. Only a SELECT is traced." : "A statement that only reads is run to be measured. One that writes is not run: its plan is estimated.")}</span>
        </>
      ) : (
        <span className="mu">{t("Write a query in the editor to see its plan.")}</span>
      )}
    </div>
  );
}
