import { useApp, useT } from "../../app/store";
import { mascot } from "../../theme";
import { Art } from "../../theme/Art";

export function Welcome() {
  const t = useT();
  const { theme, show } = useApp();
  return (
    <main style={{ flex: 1, display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 18, textAlign: "center", background: "var(--bg) radial-gradient(var(--border) 1px, transparent 1px) 0 0 / 24px 24px" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 48, marginBottom: 24 }}>
        <Art svg={mascot(theme)} height={200} />
        <div style={{ textAlign: "left" }}>
          <h1 style={{ margin: 0, fontSize: 96, lineHeight: "100px", letterSpacing: "-.02em", whiteSpace: "nowrap" }}>Teiú Studio</h1>
          <div style={{ color: "var(--accent)", fontSize: 28, fontWeight: 700, marginTop: 8 }}>{t("connect · query · manage")}</div>
        </div>
      </div>
      <div className="mu" style={{ fontSize: 15 }}>{t("Add your first database to get started.")}</div>
      <div style={{ display: "flex", gap: 12, marginTop: 14 }}>
        <button className="btn pri" style={{ height: 44, padding: "0 24px", fontSize: 15 }} onClick={() => show({ name: "form", id: null })}>
          {t("New connection")}
        </button>
        <button className="btn" style={{ height: 44, padding: "0 24px", fontSize: 15, background: "var(--bg)" }} onClick={() => show({ name: "settings" })}>
          {t("Choose a theme")}
        </button>
      </div>
    </main>
  );
}
