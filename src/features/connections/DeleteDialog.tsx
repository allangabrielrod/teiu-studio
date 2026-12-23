import { useState } from "react";
import { Modal } from "../../app/Modal";
import { useApp, useT } from "../../app/store";
import type { Profile } from "../../ipc";

export function DeleteDialog() {
  const profile = useApp((s) => s.connections.find((c) => c.id === s.deleting));
  return profile ? <Dialog key={profile.id} profile={profile} /> : null;
}

function Dialog({ profile }: { profile: Profile }) {
  const t = useT();
  const { askDelete, remove } = useApp();
  const [typed, setTyped] = useState("");
  const locked = profile.environment === "production" && typed !== profile.name;
  return (
    <Modal label={t("Delete connection")} onClose={() => askDelete(null)} width={440}>
      <h2>{t("Delete")} {profile.name}?</h2>
      <div>{t("teiu studio forgets this connection and its saved password, and AI assistants lose access to it. The database itself is not touched. Saved queries and history are kept.")}</div>
      {profile.environment === "production" && (
        <label className="field">
          {t("Type {0} to continue", profile.name)}
          <input value={typed} onChange={(e) => setTyped(e.target.value)} autoFocus />
        </label>
      )}
      <div className="acts">
        <button className="btn" onClick={() => askDelete(null)}>{t("Cancel")}</button>
        <button className="btn bad" disabled={locked} onClick={() => void remove(profile.id)}>{t("Delete connection")}</button>
      </div>
    </Modal>
  );
}
