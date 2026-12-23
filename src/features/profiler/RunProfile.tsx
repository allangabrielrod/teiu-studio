import { useApp, useT } from "../../app/store";
import type { Run } from "../results/run";
import { formatMs } from "./profiler";

/** The Profile view tab: what teiu studio measured for the last run, network included. */
export function RunProfile({ run }: { run: Run }) {
  const t = useT();
  const show = useApp((s) => s.show);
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
      <span className="mu">{t("Measured by teiu studio for this run, network included.")}</span>
      <button className="btn" onClick={() => show({ name: "profiler" })}>{t("Open profiler")}</button>
    </div>
  );
}
