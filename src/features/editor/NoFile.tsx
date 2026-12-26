import { useEffect, useState } from "react";
import { keyLabel } from "../../app/shortcuts";
import { useApp, useT } from "../../app/store";
import { api, type RecentFile } from "../../ipc";
import { mascot } from "../../theme";
import { Art } from "../../theme/Art";

/** What the editor shows once every tab is closed. */
export function NoFile() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const { newTab, openFiles, notifyError } = useApp();
  const [recent, setRecent] = useState<RecentFile[]>([]);
  const load = () => api.recentFiles().then(setRecent, notifyError);
  useEffect(() => void load(), []);

  const choose = () => api.chooseSqlFiles().then(openFiles, notifyError);
  const reopen = (path: string) =>
    api.openRecentFile(path).then((file) => {
      openFiles([file]);
      // One that is gone has left the list.
      if (file.status === "refused") return load();
    }, notifyError);

  return (
    <div className="no-file">
      <Art svg={mascot(theme)} height={96} />
      <b className="no-file-title">{t("No file open")}</b>
      <span className="mu">{t("Start a new query, open a file or drag a .sql file here.")}</span>
      <div className="no-file-actions">
        <button className="btn pri" onClick={newTab}>{t("New query")}</button>
        <button className="btn" onClick={() => void choose()}>{t("Open file…")}</button>
      </div>
      <span className="mu mono">{keyLabel("T")}</span>
      {recent.length > 0 && (
        <div className="recent-files">
          <div className="cap">{t("Recent files")}</div>
          {recent.map((file) => (
            <button key={file.path} className="btn mono" title={file.path} onClick={() => void reopen(file.path)}>
              <span>{file.name}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
