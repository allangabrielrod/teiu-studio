import { useEffect, useState } from "react";
import { useT } from "../../app/store";
import type { Privilege, Privileges, Role, Roles } from "../../ipc";
import {
  allRoles, flags, generatePassword, groupsOf, holds, inheritedFrom, memberships, PRIVILEGES, privilegeKey, wouldLoop,
  type Flag,
} from "./model";
import { emptyUsers, targetKey, useUsers, type Scope, type Tab, type Target } from "./store";

interface Props {
  target: Target;
  data: Roles;
  selected: Role;
  scope: Scope;
  onDrop(): void;
}

export function RoleDetail({ target, data, selected, scope, onDrop }: Props) {
  const t = useT();
  const stored = useUsers((s) => s.targets[targetKey(target)]?.tab);
  const show = useUsers((s) => s.show);
  const group = scope === "groups";
  const tab: Tab = stored && (group || stored !== "members") ? stored : group ? "members" : "attributes";
  const tabButton = (id: Tab, label: string) => (
    <button className={`tab ${tab === id ? "on" : ""}`} aria-pressed={tab === id} onClick={() => show(target, { tab: id })}>{t(label)}</button>
  );
  const locked = selected.current ? "The account used by this connection cannot be deleted" : !selected.editable ? "This account cannot change this role" : null;

  return (
    <div className="udet">
      <div className="bar">
        <b className="mono">{selected.name}</b>
        <span className="chip">{t(selected.login ? "user" : "group")}</span>
        <button className="btn bad sp" disabled={!!locked} title={locked ? t(locked) : undefined} onClick={onDrop}>
          {t(group ? "Delete group…" : "Delete user…")}
        </button>
      </div>
      <div className="bar tabbar">
        {group && tabButton("members", "Members")}
        {tabButton("attributes", "Attributes")}
        {tabButton("memberOf", "Member of")}
        {tabButton("privileges", "Privileges")}
      </div>
      {tab === "attributes" ? (
        <Attributes target={target} data={data} selected={selected} />
      ) : tab === "members" ? (
        <Members target={target} data={data} selected={selected} />
      ) : tab === "memberOf" ? (
        <MemberOf target={target} data={data} selected={selected} />
      ) : (
        <PrivilegesPane target={target} data={data} selected={selected} />
      )}
    </div>
  );
}

type PaneProps = Pick<Props, "target" | "data" | "selected">;

const useTarget = (target: Target) => useUsers((s) => s.targets[targetKey(target)]) ?? emptyUsers;

function Attributes({ target, data, selected }: PaneProps) {
  const t = useT();
  const { drafts } = useTarget(target);
  const { edit, show } = useUsers();
  const [visible, setVisible] = useState(false);
  const draft = drafts[selected.name];
  const superuser = !!data.roles.find((r) => r.current)?.superuser;
  const off = !selected.editable;
  const flagOff = (flag: Flag) =>
    off ||
    (flag === "superuser" && !superuser) ||
    // The connection would lock itself out.
    (selected.current && (flag === "login" || flag === "superuser") && selected[flag]);
  const flip = (flag: Flag) => {
    edit(target, selected.name, (d) => ({ ...d, [flag]: !selected[flag] }));
    // Turning login on or off moves the role between the two lists.
    if (flag === "login") show(target, { selected: selected.name, scope: null, tab: "attributes" });
  };
  const set = (field: "connectionLimit" | "validUntil" | "password", value: string) =>
    edit(target, selected.name, (d) => ({ ...d, [field]: value }));

  return (
    <div className="upane">
      {!selected.editable && <div className="mu">{t("This account cannot change this role")}</div>}
      {flags.map(([flag, title, help, sql]) => (
        <label key={flag} className="uopt">
          <input type="checkbox" checked={selected[flag]} disabled={flagOff(flag)} onChange={() => flip(flag)} />
          <span><b>{t(title)}</b><small>{t(help)}</small></span>
          <code>{sql}</code>
        </label>
      ))}
      <div className="ufields">
        <label>
          {t("Connection limit")}
          <input className="mono" type="number" min="-1" value={draft?.connectionLimit ?? selected.connectionLimit} disabled={off} onChange={(e) => set("connectionLimit", e.target.value)} />
          <small>{t("-1 means no limit")}</small>
        </label>
        <label>
          {t("Expires on")}
          <input className="mono" type="date" value={selected.validUntil ?? ""} disabled={off} onChange={(e) => set("validUntil", e.target.value)} />
          <small>{t("Empty means it never expires")}</small>
        </label>
      </div>
      {selected.login && (
        <div className="ufields">
          <label>
            {t("New password")}
            <input className="mono" type={visible ? "text" : "password"} autoComplete="new-password" placeholder={t("Unchanged")} value={draft?.password ?? ""} disabled={!selected.passwordEditable} onChange={(e) => set("password", e.target.value)} />
            <small>{t("Sent only to the server. Teiú Studio does not save it.")}</small>
            {selected.current && draft?.password && <small>{t("This is the account of this connection: update its password in the connection afterwards.")}</small>}
          </label>
          <div className="ubtns">
            <button className="btn" disabled={!selected.passwordEditable} onClick={() => set("password", generatePassword())}>{t("Generate")}</button>
            <button className="btn" onClick={() => setVisible(!visible)}>{t(visible ? "Hide" : "Show")}</button>
          </div>
        </div>
      )}
    </div>
  );
}

function Members({ target, data, selected }: PaneProps) {
  const t = useT();
  const { drafts } = useTarget(target);
  const edit = useUsers((s) => s.edit);
  const all = memberships(data, drafts);
  const count = all.filter((m) => m.group === selected.name).length;

  return (
    <div className="upane">
      <div className="mu">{count === 1 ? t("1 member") : t("{0} members", count)}</div>
      {allRoles(data, drafts)
        .filter((r) => !r.system && r.name !== selected.name)
        .map((r) => {
          const found = all.find((m) => m.group === selected.name && m.member === r.name);
          const loop = !found && wouldLoop(all, r.name, selected.name);
          const help = loop
            ? t("This group is already a member of that role")
            : found && !found.inherits && found.admin
              ? t("Can manage it, without its privileges")
              : groupsOf(all, r.name).join(", ") || t("No groups");
          return (
            <label key={r.name} className="uopt">
              <input type="checkbox" checked={!!found} disabled={loop || !selected.grantable} onChange={() => edit(target, r.name, (d) => ({ ...d, groups: { ...d.groups, [selected.name]: !found } }))} />
              <span><b className="mono">{r.name}</b><small>{help}</small></span>
              <code>{t(r.login ? "user" : "group")}</code>
            </label>
          );
        })}
    </div>
  );
}

/** The schema whose tables the screen shows, read when a pane first needs it. */
function useSchema(target: Target): Privileges | undefined {
  const { schema, schemas, loadError } = useTarget(target);
  const loadSchema = useUsers((s) => s.loadSchema);
  const found = schemas[schema];
  useEffect(() => {
    if (!found && !loadError) void loadSchema(target, schema);
    // A database without the schema shows its first one.
    else if (found && !found.schemas.includes(schema) && found.schemas.length) void loadSchema(target, found.schemas[0]);
  }, [schema, found, loadError]);
  return found;
}

function MemberOf({ target, data, selected }: PaneProps) {
  const t = useT();
  const { drafts } = useTarget(target);
  const edit = useUsers((s) => s.edit);
  const privileges = useSchema(target);
  const all = memberships(data, drafts);
  const listed = allRoles(data, drafts).filter(
    // Users and built-in roles only show when it already belongs to them.
    (r) => r.name !== selected.name && ((!r.login && !r.system) || data.memberships.some((m) => m.member === selected.name && m.group === r.name)),
  );

  return (
    <div className="upane">
      <div className="mu">{t("Privileges granted to a group are inherited by its members.")}</div>
      {listed.map((r) => {
        const found = all.find((m) => m.member === selected.name && m.group === r.name);
        const loop = !found && wouldLoop(all, selected.name, r.name);
        const granted = privileges ? PRIVILEGES.filter((p) => privileges.tables.some((table) => holds(privileges, drafts, r.name, table.name, p))).join(", ") : "";
        const help = loop ? t("Already a member of this role") : found && !found.inherits && found.admin ? t("Can manage it, without its privileges") : granted;
        return (
          <label key={r.name} className="uopt">
            <input type="checkbox" checked={!!found} disabled={loop || !r.grantable} onChange={() => edit(target, selected.name, (d) => ({ ...d, groups: { ...d.groups, [r.name]: !found } }))} />
            <span><b className="mono">{r.name}</b><small>{help}</small></span>
          </label>
        );
      })}
    </div>
  );
}

function PrivilegesPane({ target, data, selected }: PaneProps) {
  const t = useT();
  const { drafts } = useTarget(target);
  const { edit, loadSchema } = useUsers();
  const privileges = useSchema(target);
  if (!privileges) return <div className="upane"><span className="spin small" /></div>;
  const { schema, tables } = privileges;

  const set = (changes: [table: string, privilege: Privilege, on: boolean][]) =>
    edit(target, selected.name, (d) => ({
      ...d,
      privileges: { ...d.privileges, ...Object.fromEntries(changes.map(([table, p, on]) => [privilegeKey(schema, table, p), on])) },
    }));
  const changeable = (p: Privilege) => (selected.superuser ? [] : tables.filter((table) => table.grantable.includes(p)));
  const toggleColumn = (p: Privilege) => {
    const every = changeable(p).every((table) => holds(privileges, drafts, selected.name, table.name, p));
    set(changeable(p).map((table) => [table.name, p, !every]));
  };

  return (
    <div className="upane">
      <div className="mu">
        {t("Database {0} · schema", target.database)}{" "}
        <select aria-label={t("Schema")} value={schema} onChange={(e) => void loadSchema(target, e.target.value)}>
          {privileges.schemas.map((name) => <option key={name}>{name}</option>)}
        </select>
      </div>
      <table className="upriv">
        <thead>
          <tr>
            <th>{t("table")}</th>
            {PRIVILEGES.map((p) => (
              <th key={p}>
                <button className="ucol" disabled={!changeable(p).length} title={t("Grant or revoke on all tables")} onClick={() => toggleColumn(p)}>{p}</button>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {tables.map((table) => (
            <tr key={table.name}>
              <td className="mono">{table.name}</td>
              {PRIVILEGES.map((p) => {
                const direct = holds(privileges, drafts, selected.name, table.name, p);
                const via = selected.superuser ? null : inheritedFrom(data, drafts, privileges, selected.name, table.name, p);
                const touched = drafts[selected.name]?.privileges[privilegeKey(schema, table.name, p)] !== undefined;
                return (
                  <td key={p} className={touched ? "ch" : ""}>
                    <label>
                      <input
                        type="checkbox"
                        aria-label={t("{0} on {1}", p, table.name)}
                        checked={selected.superuser || direct || !!via}
                        disabled={selected.superuser || !table.grantable.includes(p) || (!!via && !direct)}
                        onChange={() => set([[table.name, p, !direct]])}
                      />
                      <small className="mono">{direct ? "" : via}</small>
                    </label>
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
      {!tables.length && <div className="mu">{t("No tables")}</div>}
      <div className="mu">
        {t(selected.superuser ? "A superuser has every privilege." : "A group name under a box means the privilege is inherited from it.")}
      </div>
    </div>
  );
}
