/** The top of Settings › Updates: the installed version and the same states, inline.
 * Restarting goes through the dialog, which says what would be lost. */
import { version } from "../../../package.json";
import { shortDate } from "../../app/dates";
import { useApp, useT } from "../../app/store";
import { mascot } from "../../theme";
import { Art } from "../../theme/Art";
import { Bar, Failed, Notes } from "./parts";
import { failureTitle, useUpdate } from "./store";

export function UpdateCard() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const language = useApp((s) => s.language);
  const { status, info, failure, lastCheck, check, skip, download, cancel, installOnQuit, show, retry } = useUpdate();
  const today = lastCheck !== null && new Date(lastCheck).toDateString() === new Date().toDateString();
  const checked = lastCheck === null ? t("Never checked") : today ? t("Last checked today") : t("Last checked {0}", shortDate(lastCheck, language));

  return (
    <div className="upcard">
      <div className="uphead">
        <Art svg={mascot(theme)} height={44} />
        <div>
          <div className="upver">Teiú Studio {version}</div>
          <div className="mu">
            {t("Installed version")} · {checked}
          </div>
        </div>
        {status === "checking" && <span className="mu" role="status">{t("Checking…")}</span>}
        {(status === "idle" || status === "current") && <button className="btn" onClick={() => void check(true)}>{t("Check now")}</button>}
      </div>
      {status === "current" && <div role="status">{t("You have the newest version.")}</div>}
      {status === "available" && info && (
        <>
          <b>{t("Teiú Studio {0} is available", info.version)}</b>
          <Notes notes={info.notes} />
          <div className="upacts">
            <button className="btn pri" onClick={() => void download()}>{t("Download and install")}</button>
            <button className="btn" onClick={skip}>{t("Skip this version")}</button>
          </div>
        </>
      )}
      {status === "downloading" && (
        <>
          <b>{t("Downloading update")}</b>
          <Bar />
          <div className="upacts">
            <button className="btn" onClick={() => void cancel()}>{t("Cancel download")}</button>
          </div>
        </>
      )}
      {status === "ready" && info && (
        <>
          <b>{t("Ready to install {0}", info.version)}</b>
          <div className="mu">{t("The signature was verified. Teiú Studio will close and open again.")}</div>
          <div className="upacts">
            <button className="btn pri" onClick={() => show(true)}>{t("Restart now")}</button>
            <button className="btn" onClick={() => void installOnQuit()}>{t("Install when I quit")}</button>
          </div>
        </>
      )}
      {status === "onQuit" && (
        <>
          <div role="status">{t("The update will be installed when you quit.")}</div>
          <div className="upacts">
            <button className="btn" onClick={() => show(true)}>{t("Restart now")}</button>
          </div>
        </>
      )}
      {status === "installing" && <div className="mu" role="status">{t("Restarting…")}</div>}
      {status === "error" && failure && (
        <>
          <b>{t(failureTitle(failure))}</b>
          <Failed />
          <div className="upacts">
            <button className="btn pri" onClick={() => void retry()}>{t("Try again")}</button>
          </div>
        </>
      )}
    </div>
  );
}
