import { useState } from "react";
import { useApp, useT } from "../../app/store";
import { suggestIndex, type Plan } from "./plan";

/** `hint` says where a suggestion goes when it is not a script for the editor. */
export function Steps({ plan, hint }: { plan: Plan; hint?: string }) {
  const t = useT();
  const copy = useApp((s) => s.copyToEditor);
  const [selected, setSelected] = useState(() => plan.steps.reduce((worst, step, i) => (step.ms > plan.steps[worst].ms ? i : worst), 0));
  const step = plan.steps[selected];
  const suggestion = step.node ? suggestIndex(step.node) : step.suggestion;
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
              <span className="mono" style={{ whiteSpace: "nowrap" }}>{plan.estimated ? x.rows : `${x.ms.toFixed(1)} ms · ${x.share}%`}</span>
            </span>
            {!plan.estimated && <span className="meter" style={{ display: "block" }}><i style={{ width: `${x.share}%` }} /></span>}
          </button>
        ))}
      </section>
      <section className="panel" style={{ width: 300, padding: 16, gap: 12, overflow: "auto" }}>
        <div className="cap" style={{ padding: 0 }}>{t("Selected step")}</div>
        <b style={{ fontSize: 17 }}>{step.name}</b>
        <div>{t(step.note)}</div>
        {step.info && <div className="mono" style={{ overflowWrap: "anywhere" }}>{step.info}</div>}
        {!plan.estimated && <div className="mu">{t("Share of time: {0}", `${step.share}%`)}</div>}
        {suggestion && (
          <>
            <div className="cap" style={{ padding: "16px 0 0" }}>{t("Suggestion")}</div>
            <pre className="mono" style={{ margin: 0, padding: 10, background: "var(--bg)", borderRadius: 6, whiteSpace: "pre-wrap" }}>{suggestion}</pre>
            {!hint && <button className="btn" style={{ flex: "none" }} onClick={() => copy(suggestion)}>{t("Copy to editor")}</button>}
            {hint && <div>{t(hint)}</div>}
            <div className="mu">{t("Check it on a copy of your data before using it.")}</div>
          </>
        )}
      </section>
    </div>
  );
}
