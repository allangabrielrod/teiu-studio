import { useEffect, useState } from "react";
import { Modal } from "../../app/Modal";
import { useT } from "../../app/store";
import { api } from "../../ipc";
import { fileSize } from "../backup/backup";
import { Bar, Failed, Notes } from "./parts";
import { failureTitle, useUpdate } from "./store";
import { workInProgress } from "./work";

export function UpdateDialog() {
  const t = useT();
  const { dialog, status, info, failure, show, skip, download, cancel, installOnQuit, restart, retry, dismiss } = useUpdate();
  const deciding = dialog && (status === "ready" || status === "onQuit");
  /** Whether a server has work that is not committed; `null` until it is known. */
  const [uncommitted, setUncommitted] = useState<boolean | null>(null);
  useEffect(() => {
    if (!deciding) return;
    let current = true;
    setUncommitted(null);
    // When it cannot be told, it is said.
    void api.uncommittedWork().catch(() => true).then((found) => current && setUncommitted(found));
    return () => void (current = false);
  }, [deciding]);
  if (!dialog || status === "idle" || status === "current" || status === "checking") return null;
  // An installation under way cannot be left.
  const close = () => status !== "installing" && show(false);
  const work = deciding ? workInProgress() : null;

  return (
    <Modal label={t("Updates")} onClose={close}>
      {status === "available" && info && (
        <>
          <h2>{t("Teiú Studio {0} is available", info.version)}</h2>
          <div className="mu">
            {t("You have {0}.", info.currentVersion)}
            {info.size !== null && ` ${t("The download is {0}.", fileSize(info.size))}`}
          </div>
          <Notes notes={info.notes} />
          <div className="upacts">
            <button className="btn upleft" onClick={skip}>{t("Skip this version")}</button>
            <button className="btn" onClick={close}>{t("Later")}</button>
            <button className="btn pri" onClick={() => void download()}>{t("Download and install")}</button>
          </div>
        </>
      )}
      {status === "downloading" && (
        <>
          <h2>{t("Downloading update")}</h2>
          <div className="mu">{t("You can keep working while it downloads.")}</div>
          <Bar />
          <div className="upacts">
            <button className="btn upleft" onClick={() => void cancel()}>{t("Cancel download")}</button>
            <button className="btn" onClick={close}>{t("Hide")}</button>
          </div>
        </>
      )}
      {work && info && (
        <>
          <h2>{t("Ready to install {0}", info.version)}</h2>
          <div>{t("The signature was verified. Teiú Studio will close and open again.")}</div>
          <ul className="upwarn">
            {work.running && <li>{t("A query is still running and will be cancelled.")}</li>}
            {(work.unsaved || uncommitted) && <li>{t("Uncommitted or unsaved changes will be lost.")}</li>}
            <li>{t("Unsaved tabs come back after the restart.")}</li>
          </ul>
          {status === "onQuit" && <div role="status">{t("The update will be installed when you quit.")}</div>}
          <div className="upacts">
            {status === "ready" ? (
              <button className="btn" onClick={() => void installOnQuit()}>{t("Install when I quit")}</button>
            ) : (
              <button className="btn" onClick={close}>{t("Close")}</button>
            )}
            <button className="btn pri" disabled={uncommitted === null} onClick={() => void restart()}>{t("Restart now")}</button>
          </div>
        </>
      )}
      {status === "installing" && (
        <>
          <h2>{t("Restarting…")}</h2>
          <div className="upbar"><i style={{ width: "100%" }} /></div>
        </>
      )}
      {status === "error" && failure && (
        <>
          <h2>{t(failureTitle(failure))}</h2>
          <Failed />
          <div className="upacts">
            <button className="btn" onClick={dismiss}>{t("Close")}</button>
            <button className="btn pri" onClick={() => void retry()}>{t("Try again")}</button>
          </div>
        </>
      )}
    </Modal>
  );
}
