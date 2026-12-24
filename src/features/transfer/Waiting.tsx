import { useEffect, useState } from "react";
import { useApp, useT } from "../../app/store";
import { walker } from "../../theme";
import { Art } from "../../theme/Art";

/** The walking lizard, shown once a transfer takes longer than half a second. */
export function Waiting({ title, startedAt, onCancel }: { title: string; startedAt: number; onCancel(): void }) {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const [now, setNow] = useState(() => performance.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(performance.now()), 100);
    return () => clearInterval(timer);
  }, []);
  return (
    <div className="veil wait">
      <div className="dlg" role="status" style={{ alignItems: "center", textAlign: "center", width: 300 }}>
        <Art svg={walker(theme)} height={56} />
        <b>{title}</b>
        <span className="mu">{(Math.max(0, now - startedAt) / 1000).toFixed(1)} s</span>
        <button className="btn bad" onClick={onCancel}>{t("Cancel")}</button>
      </div>
    </div>
  );
}
