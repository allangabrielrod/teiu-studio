import { useT } from "../../app/store";
import { useUpdate, type Status } from "./store";

const labels: Partial<Record<Status, string>> = {
  available: "Update available",
  downloading: "Downloading update",
  ready: "Restart to update",
  onQuit: "Installs on quit",
  error: "Update failed",
};

/** Shown only while there is something to say. */
export function UpdateButton({ className = "" }: { className?: string }) {
  const t = useT();
  const status = useUpdate((s) => s.status);
  const info = useUpdate((s) => s.info);
  const show = useUpdate((s) => s.show);
  // A check of an update already found keeps its button.
  const shown = status === "checking" && info ? "available" : status;
  const label = labels[shown];
  if (!label) return null;
  return (
    <button type="button" className={`uptop ${shown === "error" ? "bad" : ""} ${className}`} onClick={() => show(true)}>
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M12 3v12M7 10l5 5 5-5M5 21h14" />
      </svg>
      <span>{t(label)}</span>
    </button>
  );
}
