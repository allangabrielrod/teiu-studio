import { useT } from "../../app/store";
import { useUpdate, type Status } from "./store";

const labels: Partial<Record<Status, string>> = {
  available: "Update available",
  downloading: "Downloading update",
  ready: "Restart to update",
  onQuit: "Installs on quit",
  installing: "Installing update",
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
    <button className={`btn update-button ${shown === "error" ? "bad" : ""} ${className}`} onClick={() => show(true)}>
      {t(label)}
    </button>
  );
}
