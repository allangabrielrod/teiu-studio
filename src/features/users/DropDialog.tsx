import { useEffect, useState } from "react";
import { errorDetail, errorMessage } from "../../app/errors";
import { useActive, useApp, useT } from "../../app/store";
import { api, toDbError, type DbError, type Review, type Roles } from "../../ipc";
import { Code } from "../code/Code";
import { TableBanner } from "../table/TableBanner";
import { label, words, type Dialect, type Scope } from "./dialect";
import { useUsers, type Target } from "./store";

interface Props {
  target: Target;
  data: Roles;
  name: string;
  group: boolean;
  scope: Scope;
  dialect: Dialect;
  onClose(): void;
}

/** Deleting is reviewed on its own, and confirmed by typing the name. */
export function DropDialog({ target, data, name, group, scope, dialect, onClose }: Props) {
  const t = useT();
  const active = useActive();
  const writable = useApp((s) => !!s.writable[target.connectionId]);
  const { load, discard } = useUsers();
  const found = data.roles.find((r) => r.name === name);
  const hands = !!found && dialect.heir(found);
  // Another engine may hand things to its built-in owner, `dbo`.
  const heirs = hands ? data.roles.filter((r) => !r.server && r.name !== name && (!r.system || r.name === "dbo")) : [];
  const [heir, setHeir] = useState((heirs.find((r) => r.current || r.name === "dbo") ?? heirs[0])?.name ?? "");
  const [review, setReview] = useState<Review | null>(null);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<DbError | null>(null);
  const members = data.memberships.filter((m) => m.group === name).length;
  const title = t(words(dialect, scope).remove);
  const blocked = !active || active.readOnly || (active.environment === "production" && !writable);

  useEffect(() => {
    let current = true;
    setReview(null);
    setError(null);
    api.previewRoleDrop(target.connectionId, name, heir).then(
      (found) => current && setReview(found),
      (e) => current && setError(toDbError(e)),
    );
    return () => { current = false; };
  }, [heir]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, busy]);

  const confirm = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!review?.token || typed !== label(name) || blocked || busy) return;
    setBusy(true);
    setError(null);
    try {
      await api.applyRoleChanges(target.connectionId, review.token, typed);
    } catch (e) {
      setError(toDbError(e));
      setBusy(false);
      // Without a transaction the review cannot run again.
      if (!review.atomic) setReview({ ...review, token: null });
      return;
    }
    useApp.getState().historyChanged();
    useApp.getState().refresh(target.connectionId);
    discard(target, name);
    onClose();
    await load(target);
  };

  return (
    <div className="veil">
      <form className="dbox udlg udrop" role="dialog" aria-modal="true" aria-label={title} onSubmit={(e) => void confirm(e)}>
        <h2>{title} <span className="chip mono">{label(name)}</span></h2>
        {group && members > 0 && (
          <div role="alert" style={{ color: "var(--danger)" }}>
            {dialect.group === "role"
              ? members === 1 ? t("1 member will lose the privileges inherited from this role.") : t("{0} members will lose the privileges inherited from this role.", members)
              : members === 1 ? t("1 member will lose the privileges inherited from this group.") : t("{0} members will lose the privileges inherited from this group.", members)}
          </div>
        )}
        {hands && (
          <label className="ulab">
            {t(dialect.logins ? "Give the schemas and roles it owns to" : "Give the objects it owns to")}
            <select value={heir} disabled={busy} onChange={(e) => setHeir(e.target.value)}>
              {heirs.map((r) => <option key={r.name}>{r.name}</option>)}
            </select>
          </label>
        )}
        {scope === "logins" && <div className="mu">{t("Database users of this login are not deleted: they stay without a login.")}</div>}
        {review && (
          <div className="gsql mono">
            {review.statements.map((sql, i) => <div key={i} className="sl"><span><Code code={sql} engine={dialect.engine} /></span></div>)}
          </div>
        )}
        {!!review?.elsewhere.length && (
          <div role="alert" style={{ color: "var(--danger)" }}>
            {t("It also owns objects or holds privileges in these databases: {0}. Run REASSIGN OWNED and DROP OWNED in each of them first.", review.elsewhere.join(", "))}
          </div>
        )}
        {!!review?.owns && (
          <div role="alert" style={{ color: "var(--danger)" }}>
            {t("It owns {0} objects, which deleting it would destroy, so Teiú Studio does not delete it. Drop or move them first.", review.owns)}
          </div>
        )}
        {error && (
          <div className="err" role="alert">
            <div className="mono">{errorMessage(t, error)}</div>
            {error.detail && <div className="mono">{errorDetail(t, error)}</div>}
          </div>
        )}
        {active && <TableBanner connectionId={target.connectionId} />}
        <div className="mu">{t("This cannot be undone. Type the name to confirm.")}</div>
        <label className="ulab">
          {t("Name")}
          <input autoFocus value={typed} spellCheck={false} autoCapitalize="off" autoComplete="off" onChange={(e) => setTyped(e.target.value)} />
        </label>
        <div className="urowf" style={{ justifyContent: "flex-end" }}>
          <button type="button" className="btn" disabled={busy} onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn bad" disabled={!review?.token || typed !== label(name) || blocked || busy}>{title}</button>
        </div>
      </form>
    </div>
  );
}
