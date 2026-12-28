import { useState } from "react";
import { useActive, useApp, useT } from "../../app/store";
import { Code } from "../code/Code";
import { suggestIndex, type Plan } from "./plan";

/** `hint` says where a suggestion goes when it is not a script for the editor. */
export function Steps({ plan, hint }: { plan: Plan; hint?: string }) {
  const t = useT();
  const copy = useApp((s) => s.copyToEditor);
  const engine = useActive()?.engine;
  const [selected, setSelected] = useState(() => plan.steps.reduce((worst, step, i) => (step.ms > plan.steps[worst].ms ? i : worst), 0));
  const step = plan.steps[selected];
  const suggestion = step.node ? suggestIndex(step.node) : step.suggestion;
  return (
    <div className="panels fill">
      <section className="panel steps">
        {plan.steps.map((x, i) => (
          <button
            key={i}
            aria-pressed={i === selected}
            onClick={() => setSelected(i)}
            className="step"
            style={{ marginInlineStart: x.depth * 28 }}
          >
            <span className="step-head">
              <span className="step-name" title={x.info}>
                <b>{x.name}</b> <span className="mu">{x.info}</span>
              </span>
              <span className="mono" style={{ whiteSpace: "nowrap" }}>{plan.estimated ? x.rows : `${x.ms.toFixed(1)} ms · ${x.share}%`}</span>
            </span>
            {!plan.estimated && <span className="meter" style={{ display: "block" }}><i style={{ width: `${x.share}%` }} /></span>}
          </button>
        ))}
      </section>
      <section className="panel step-detail">
        <div className="cap">{t("Selected step")}</div>
        <b style={{ fontSize: 17 }}>{step.name}</b>
        <div>{t(step.note)}</div>
        {step.info && <div className="mono" style={{ overflowWrap: "anywhere" }}>{step.info}</div>}
        {!plan.estimated && <div className="mu">{t("Share of time: {0}", `${step.share}%`)}</div>}
        {suggestion && (
          <>
            <div className="cap next">{t("Suggestion")}</div>
            <pre className="mono sql-box"><Code code={suggestion} engine={engine} /></pre>
            {!hint && <button className="btn" style={{ flex: "none" }} onClick={() => copy(suggestion)}>{t("Copy to editor")}</button>}
            {hint && <div>{t(hint)}</div>}
            <div className="mu">{t("Check it on a copy of your data before using it.")}</div>
          </>
        )}
      </section>
    </div>
  );
}
