import { useEffect, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api } from "../../ipc";
import { mascot } from "../../theme";
import { Art } from "../../theme/Art";

/** Takes the files the system and the drops bring, and shows where a dragged one goes. */
export function FileOpening() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const [dragged, setDragged] = useState<string[]>([]);

  useEffect(() => api.onOpenedFiles(useApp.getState().openFiles, useApp.getState().notifyError), []);
  useEffect(() => api.onFilesDragged(setDragged), []);

  if (dragged.length === 0) return null;
  return (
    <div className="veil file-veil">
      <div className="file-drop" role="status">
        <Art svg={mascot(theme)} height={72} />
        <b>{t("Drop to open in a new tab")}</b>
        <span className="mu">{t("Each .sql file gets its own tab. Nothing runs until you press Run.")}</span>
      </div>
      <span className="mono file-names">{dragged.join(", ")}</span>
    </div>
  );
}
