import { engineOf, worksWith } from "../../app/engines";
import { useActive, useApp, useT } from "../../app/store";
import type { Run } from "../results/run";
import { formatMs } from "./profiler";

/** The Profile view tab: what Teiú Studio measured for the last run, network included. */
export function RunProfile({ run }: { run: Run | undefined }) {
  const t = useT();
  const show = useApp((s) => s.show);
  const engine = engineOf(useActive());
  const openProfiler = worksWith(engine, "profiler") && <button className="btn" onClick={() => show({ name: "profiler" })}>{t("Open profiler")}</button>;
  if (run?.status !== "done") {
    return (
      <div className="state">
        <span className="mu">{t("The timing of this tab's last run shows here after a query succeeds.")}</span>
        {openProfiler}
      </div>
    );
  }
  const figures: [string, string | number][] = [
    ["Total time", formatMs(run.elapsedMs)],
    ["First result after", run.firstMs === null ? "—" : formatMs(run.firstMs)],
    run.columns ? ["Rows shown", run.rows.length] : ["Rows affected", run.affected],
  ];
  return (
    <div className="state">
      <div style={{ display: "flex", gap: 10, alignSelf: "stretch" }}>
        {figures.map(([label, value]) => (
          <div key={label} className="stat">
            <span className="mu">{t(label)}</span>
            <b>{value}</b>
          </div>
        ))}
      </div>
      <span className="mu">{t("Measured by Teiú Studio for this run, network included.")}</span>
      {openProfiler}
    </div>
  );
}
