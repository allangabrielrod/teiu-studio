import { ThemeSelect } from "../../app/Chrome";
import { useApp, useT } from "../../app/store";
import { mascot } from "../../theme";

export function Welcome() {
  const t = useT();
  const { theme, show } = useApp();
  return (
    <main style={{ flex: 1, display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 18, textAlign: "center", background: "var(--bg) radial-gradient(var(--border) 1px, transparent 1px) 0 0 / 24px 24px" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 48, marginBottom: 24 }}>
        <img src={mascot(theme)} alt="" style={{ height: 200, imageRendering: "pixelated" }} />
        <div style={{ textAlign: "left" }}>
          <h1 style={{ margin: 0, fontSize: 80, lineHeight: "88px", letterSpacing: "-.02em", whiteSpace: "nowrap" }}>Teiú Studio</h1>
          <div style={{ color: "var(--accent)", fontSize: 28, fontWeight: 700, marginTop: 8 }}>{t("connect · query · manage")}</div>
        </div>
      </div>
      <div className="mu" style={{ fontSize: 15 }}>{t("Add your first database to get started.")}</div>
      <button className="btn pri" style={{ height: 44, padding: "0 24px", fontSize: 15, marginTop: 14 }} onClick={() => show({ name: "form", id: null })}>
        {t("New connection")}
      </button>
      <ThemeSelect />
    </main>
  );
}
