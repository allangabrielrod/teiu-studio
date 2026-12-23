import { useActive, useApp, useT } from "../../app/store";

/** Says whether the connection can write, and switches it in production. */
export function TableBanner({ connectionId }: { connectionId: string }) {
  const t = useT();
  const active = useActive();
  const setWritable = useApp((s) => s.setWritable);
  const writable = useApp((s) => !!s.writable[connectionId]);

  if (active?.readOnly) {
    return (
      <div className="banner">
        <b>{t("Read-only connection")}</b>
        <span className="mu">{t("Edit the connection to allow writing.")}</span>
      </div>
    );
  }
  if (active?.environment !== "production") return null;
  return (
    <div className="banner">
      <b>{t("Production")}</b>
      <span className="mu">{t(writable ? "Writing is enabled for this session." : "Read-only until you enable writing.")}</span>
      <button className="btn sp" style={{ height: 28 }} onClick={() => void setWritable(!writable)}>
        {t(writable ? "Back to read-only" : "Enable writing")}
      </button>
    </div>
  );
}
