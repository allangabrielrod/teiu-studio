import { useEffect, useState } from "react";
import { useT } from "../../app/store";
import type { Roles } from "../../ipc";
import { allRoles, generatePassword, nameError } from "./model";
import { emptyUsers, targetKey, useUsers, type Target } from "./store";

const toggle = (list: string[], item: string) => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);

export function NewRoleDialog({ target, data, group, onClose }: { target: Target; data: Roles; group: boolean; onClose(): void }) {
  const t = useT();
  const { drafts } = useUsers((s) => s.targets[targetKey(target)]) ?? emptyUsers;
  const { edit, show } = useUsers();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [visible, setVisible] = useState(false);
  const [members, setMembers] = useState<string[]>([]);
  const [groups, setGroups] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const roles = allRoles(data, drafts).filter((r) => !r.system);
  const title = t(group ? "New group" : "New user");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const create = (event: React.FormEvent) => {
    event.preventDefault();
    const wanted = name.trim();
    const problem = nameError(data, drafts, wanted) ?? (!group && !password ? "Enter or generate a password." : null);
    if (problem) return setError(problem);
    edit(target, wanted, (d) => ({
      ...d,
      create: true,
      login: !group,
      ...(group ? {} : { password }),
      groups: Object.fromEntries(groups.map((g) => [g, true])),
    }));
    for (const member of members) edit(target, member, (d) => ({ ...d, groups: { ...d.groups, [wanted]: true } }));
    show(target, { selected: wanted, scope: null, tab: null, filter: "" });
    onClose();
  };
  const chips = (names: string[], chosen: string[], set: (next: string[]) => void, disabled?: (name: string) => boolean) => (
    <div className="urowf" style={{ flexWrap: "wrap" }}>
      {names.map((n) => (
        <label key={n} className="chip">
          <input type="checkbox" checked={chosen.includes(n)} disabled={disabled?.(n)} onChange={() => set(toggle(chosen, n))} />
          {n}
        </label>
      ))}
    </div>
  );

  return (
    <div className="veil">
      <form className="dbox udlg" role="dialog" aria-modal="true" aria-label={title} onSubmit={create}>
        <h2>{title}</h2>
        <label className="ulab">
          {t("Name")}
          <input autoFocus value={name} placeholder="maria" spellCheck={false} autoCapitalize="off" onChange={(e) => { setName(e.target.value); setError(null); }} />
        </label>
        {!group && (
          <label className="ulab">
            {t("Password")}
            <span className="urowf">
              <input type={visible ? "text" : "password"} autoComplete="new-password" value={password} onChange={(e) => { setPassword(e.target.value); setError(null); }} />
              <button type="button" className="btn" onClick={() => setPassword(generatePassword())}>{t("Generate")}</button>
              <button type="button" className="btn" onClick={() => setVisible(!visible)}>{t(visible ? "Hide" : "Show")}</button>
            </span>
          </label>
        )}
        {group && (
          <div className="ulab">
            {t("Members")}
            {chips(roles.filter((r) => r.login).map((r) => r.name), members, setMembers)}
          </div>
        )}
        <div className="ulab">
          {t("Member of")}
          {chips(roles.filter((r) => !r.login).map((r) => r.name), groups, setGroups, (n) => !roles.find((r) => r.name === n)?.grantable)}
        </div>
        {error && <div role="alert" style={{ color: "var(--danger)" }}>{t(error)}</div>}
        <div className="urowf" style={{ justifyContent: "flex-end" }}>
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn pri">{t("Add to changes")}</button>
        </div>
      </form>
    </div>
  );
}
