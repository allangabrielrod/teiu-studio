/** Pieces the dialog and Settings both draw. */
import { errorMessage } from "../../app/errors";
import { useT } from "../../app/store";
import { fileSize } from "../backup/backup";
import { noteGroups } from "./notes";
import { badSignature, useUpdate } from "./store";

export function Notes({ notes }: { notes: string | null }) {
  const t = useT();
  const groups = noteGroups(notes ?? "");
  if (!groups.length) return null;
  return (
    <div className="upnotes" role="region" aria-label={t("Release notes")} tabIndex={0}>
      <div className="cap">{t("What's new")}</div>
      {groups.map((group, i) => (
        <div key={i}>
          {group.title && <b>{group.title}</b>}
          <ul>
            {group.items.map((item, n) => <li key={n}>{item}</li>)}
          </ul>
        </div>
      ))}
    </div>
  );
}

export function Bar() {
  const t = useT();
  const progress = useUpdate((s) => s.progress);
  const percent = progress?.total ? Math.min(100, Math.floor((progress.received / progress.total) * 100)) : null;
  const received = progress ? fileSize(progress.received) : "";
  return (
    <>
      <div className="upbar" role="progressbar" aria-label={t("Downloading update")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent ?? undefined}>
        <i style={{ width: `${percent ?? 0}%` }} />
      </div>
      <div className="upmeta mono">
        <span>{progress?.total ? `${received} / ${fileSize(progress.total)}` : received}</span>
        <span>{percent !== null && `${percent}%`}</span>
      </div>
    </>
  );
}

/** What failed, in plain words, and that this version is still the one running. */
export function Failed() {
  const t = useT();
  const failure = useUpdate((s) => s.failure);
  const current = useUpdate((s) => s.info?.currentVersion);
  if (!failure) return null;
  return (
    <>
      <div role="alert">
        {errorMessage(t, failure.error)}
        {failure.during !== "install" && !badSignature(failure) && ` ${t("Nothing was installed.")}`}
        {current && ` ${t("You are still on {0}.", current)}`}
      </div>
      {failure.error.detail && <div className="mono mu update-detail">{failure.error.detail}</div>}
    </>
  );
}
