import { useEffect, useState } from "react";
import { useT } from "../../app/store";
import type { Roles } from "../../ipc";
import { isGroup, label, SERVER, words, type Dialect, type Scope } from "./dialect";
import { allRoles, generatePassword, nameError } from "./model";
import { emptyUsers, targetKey, useUsers, type Target } from "./store";
import { useUnsaved } from "../update/unsaved";

const toggle = (list: string[], item: string) => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);

interface Props {
  target: Target;
  data: Roles;
  dialect: Dialect;
  scope: Scope;
  onClose(): void;
}

export function NewRoleDialog({ target, data, dialect, scope, onClose }: Props) {
  const t = useT();
  const { drafts } = useUsers((s) => s.targets[targetKey(target)]) ?? emptyUsers;
  const { edit, show } = useUsers();
  const [name, setName] = useState("");
  const [host, setHost] = useState("%");
  const [password, setPassword] = useState("");
  const [visible, setVisible] = useState(false);
  const [members, setMembers] = useState<string[]>([]);
  const [groups, setGroups] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const group = scope === "groups";
  const server = scope === "logins";
  const roles = allRoles(data, drafts).filter((r) => r.server === server);
  const title = t(words(dialect, scope).create);
  // With logins of its own, a database user has no password: it takes a login's.
  const needsLogin = dialect.logins && scope === "users";
  const needsPassword = !group && !needsLogin;
  // A login takes one user in each database.
  const taken = new Set(allRoles(data, drafts).flatMap((r) => (!r.server && r.mapped ? [label(r.mapped)] : [])));
  const logins = needsLogin ? allRoles(data, drafts).filter((r) => r.server && !r.group && !r.system && !taken.has(label(r.name))) : [];
  const [login, setLogin] = useState("");
  const chosen = login || logins[0]?.name || "";

  useUnsaved(!!name || !!password);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const create = (event: React.FormEvent) => {
    event.preventDefault();
    const wanted = name.trim();
    const key = server ? SERVER + wanted : dialect.hosts ? `${wanted}@${group ? "%" : host.trim()}` : wanted;
    const problem =
      nameError(dialect, data, drafts, wanted, key) ??
      (needsPassword && !password ? "Enter or generate a password." : null) ??
      (needsLogin && !chosen ? "Choose the login of the user" : null) ??
      (dialect.hosts && !group && !/^[A-Za-z0-9._%:/-]+$/.test(host.trim()) ? "Enter the host the account signs in from" : null);
    if (problem) return setError(problem);
    edit(target, key, (d) => ({
      ...d,
      create: true,
      login: !group,
      ...(dialect.loginIsKind ? {} : { group, server }),
      ...(dialect.engine === "oracle" ? { connect: !group } : {}),
      ...(needsPassword ? { password } : {}),
      ...(needsLogin ? { loginName: chosen } : {}),
      groups: Object.fromEntries(groups.map((g) => [g, true])),
    }));
    for (const member of members) edit(target, member, (d) => ({ ...d, groups: { ...d.groups, [key]: true } }));
    show(target, { selected: key, scope: null, tab: null, filter: "" });
    onClose();
  };
  const chips = (names: string[], chosen: string[], set: (next: string[]) => void, disabled?: (name: string) => boolean) => (
    <div className="urowf" style={{ flexWrap: "wrap" }}>
      {names.map((n) => (
        <label key={n} className="chip">
          <input type="checkbox" checked={chosen.includes(n)} disabled={disabled?.(n)} onChange={() => set(toggle(chosen, n))} />
          {label(n)}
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
          <input autoFocus value={name} placeholder={dialect.uppercase ? "MARIA" : "maria"} spellCheck={false} autoCapitalize="off" onChange={(e) => { setName(dialect.uppercase ? e.target.value.toUpperCase() : e.target.value); setError(null); }} />
        </label>
        {dialect.hosts && !group && (
          <label className="ulab">
            {t("Host it signs in from")}
            <input className="mono" value={host} spellCheck={false} autoCapitalize="off" onChange={(e) => { setHost(e.target.value); setError(null); }} />
          </label>
        )}
        {needsLogin && (
          <label className="ulab">
            {t("Login")}
            <select value={chosen} onChange={(e) => setLogin(e.target.value)}>
              {logins.map((r) => <option key={r.name} value={r.name}>{label(r.name)}</option>)}
            </select>
          </label>
        )}
        {needsPassword && (
          <label className="ulab">
            {t("Password")}
            <span className="urowf">
              <input type={visible ? "text" : "password"} autoComplete="new-password" value={password} onChange={(e) => { setPassword(e.target.value); setError(null); }} />
              <button type="button" className="btn" onClick={() => setPassword(generatePassword())}>{t("Generate")}</button>
              <button type="button" className="btn" onClick={() => setVisible(!visible)}>{t(visible ? "Hide" : "Show")}</button>
            </span>
            {!dialect.atomic || dialect.logins ? <small className="mu">{t(dialect.passwordNote)}</small> : null}
          </label>
        )}
        {group && (
          <div className="ulab">
            {t("Members")}
            {chips(roles.filter((r) => !isGroup(dialect, r) && !r.system).map((r) => r.name), members, setMembers)}
          </div>
        )}
        <div className="ulab">
          {t("Member of")}
          {chips(roles.filter((r) => isGroup(dialect, r) && (!r.system || (dialect.systemGroups && label(r.name) !== "public"))).map((r) => r.name), groups, setGroups, (n) => !roles.find((r) => r.name === n)?.grantable)}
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
