/** What the dialog and Settings both show of an update, one view per state. */
import type { ReactNode } from "react";
import { errorMessage } from "../../app/errors";
import { useT } from "../../app/store";
import { fileSize } from "../backup/backup";
import { useUpdate } from "./store";
import { workInProgress } from "./work";

function Versions() {
  const t = useT();
  const info = useUpdate((s) => s.info);
  if (!info) return null;
  return (
    <div className="mu">
      {t("Version {0} is available. You have {1}.", info.version, info.currentVersion)}
      {info.size !== null && ` · ${fileSize(info.size)}`}
    </div>
  );
}

function Actions({ children }: { children: ReactNode }) {
  return <div className="acts">{children}</div>;
}

/** `close` hides the dialog; Settings has nothing to hide. */
export function UpdatePanel({ close }: { close?: () => void }) {
  const t = useT();
  const { status, info, progress, failure, download, cancel, skip, installOnQuit, restart, retry } = useUpdate();

  if (status === "available" && info)
    return (
      <div className="update">
        <Versions />
        {info.notes && (
          <div className="update-notes" role="region" aria-label={t("Release notes")} tabIndex={0}>
            {info.notes}
          </div>
        )}
        <Actions>
          <button className="btn lead" onClick={skip}>{t("Skip this version")}</button>
          {close && <button className="btn" onClick={close}>{t("Later")}</button>}
          <button className="btn pri" onClick={() => void download()}>{t("Download and install")}</button>
        </Actions>
      </div>
    );

  if (status === "downloading") {
    const percent = progress?.total ? Math.min(100, Math.floor((progress.received / progress.total) * 100)) : null;
    return (
      <div className="update">
        <Versions />
        <progress aria-label={t("Downloading update")} max={100} value={percent ?? undefined} />
        <div className="mono">{percent !== null ? `${percent}%` : progress ? fileSize(progress.received) : ""}</div>
        <Actions>
          <button className="btn" onClick={() => void cancel()}>{t("Cancel download")}</button>
          {close && <button className="btn pri" onClick={close}>{t("Hide")}</button>}
        </Actions>
      </div>
    );
  }

  if ((status === "ready" || status === "onQuit") && info) {
    const work = workInProgress();
    return (
      <div className="update">
        <div>{t("Version {0} is downloaded and verified.", info.version)}</div>
        {work.running && <div className="err" role="alert">{t("A query or a file operation is running. Restarting stops it.")}</div>}
        {work.unsaved && <div className="err" role="alert">{t("You have uncommitted or unsaved changes. Restarting discards them.")}</div>}
        <div className="mu">{t("The text of the editor tabs is kept.")}</div>
        {status === "onQuit" && <div className="mu">{t("It will be installed when you quit.")}</div>}
        <Actions>
          {status === "ready" && <button className="btn" onClick={() => void installOnQuit()}>{t("Install when I quit")}</button>}
          {close && status === "onQuit" && <button className="btn" onClick={close}>{t("Close")}</button>}
          <button className="btn pri" onClick={() => void restart()}>{t("Restart now")}</button>
        </Actions>
      </div>
    );
  }

  if (status === "installing")
    return (
      <div className="update" role="status">
        {t("Installing update")}…
      </div>
    );

  if (status === "error" && failure)
    return (
      <div className="update">
        <div className="err" role="alert">{errorMessage(t, failure.error)}</div>
        {failure.during !== "install" && <div>{t("Nothing was installed.")}</div>}
        {failure.error.detail && <div className="mono mu update-detail">{failure.error.detail}</div>}
        <Actions>
          {close && <button className="btn" onClick={close}>{t("Close")}</button>}
          <button className="btn pri" onClick={() => void retry()}>{t("Try again")}</button>
        </Actions>
      </div>
    );

  return null;
}
