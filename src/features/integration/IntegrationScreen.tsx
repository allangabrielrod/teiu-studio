import { useState } from "react";
import { errorMessage } from "../../app/errors";
import { useApp, useT } from "../../app/store";
import { appIcon } from "../../theme/appIcon";
import { choose, options } from "./options";
import { useIntegration } from "./store";

/** The first run on Linux, whose packages have no install wizard. */
export function IntegrationScreen() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const { status, busy, error, apply, dismiss } = useIntegration();
  const [choices, setChoices] = useState({ defaultApp: true, openWith: true, menu: true });
  if (!status) return null;
  const list = options(status.kind);
  // What the package did stays ticked whatever was chosen.
  const ticked = { ...choices };
  for (const { key, fixed } of list) if (fixed) ticked[key] = true;
  return (
    <main className="integration">
      <div className="integration-card">
        <div className="integration-head">
          <img src={appIcon(theme, false)} width={48} height={48} alt="" />
          <div>
            <h1>{t("Set up Teiú Studio")}</h1>
            <span className="mu">{t("You can change this later in Settings.")}</span>
          </div>
        </div>
        {list.map(({ key, name, help, fixed }) => (
          <label key={key}>
            <span>
              <span>{t(name)}</span>
              <span className="mu">{t(help)}</span>
            </span>
            <input type="checkbox" checked={ticked[key]} disabled={fixed || busy} onChange={(e) => setChoices(choose(ticked, key, e.target.checked))} />
          </label>
        ))}
        {error && <div className="err" role="alert">{errorMessage(t, error)}</div>}
        <div className="integration-actions">
          <button className="btn" disabled={busy} onClick={dismiss}>{t("Not now")}</button>
          <button className="btn pri" disabled={busy} onClick={() => void apply(ticked)}>{t("Apply")}</button>
        </div>
      </div>
    </main>
  );
}
