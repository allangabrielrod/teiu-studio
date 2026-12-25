import { useEffect, useState } from "react";
import { useT } from "../../app/store";
import type { Privilege, Privileges, Role, Roles } from "../../ipc";
import { isGroup, label, scopeOf, words, type Dialect, type Flag } from "./dialect";
import {
  allRoles, denied, generatePassword, groupsOf, holds, inheritedFrom, memberships, PRIVILEGES, privilegeKey, wouldLoop,
} from "./model";
import { emptyUsers, targetKey, useUsers, type Tab, type Target } from "./store";

interface Props {
  target: Target;
  data: Roles;
  selected: Role;
  dialect: Dialect;
  onDrop(): void;
}

export function RoleDetail({ target, data, selected, dialect, onDrop }: Props) {
  const t = useT();
  const stored = useUsers((s) => s.targets[targetKey(target)]?.tab);
  const show = useUsers((s) => s.show);
  const group = isGroup(dialect, selected);
  const scope = scopeOf(dialect, selected);
  const word = words(dialect, scope);
  const attributes = dialect.flags(selected).length > 0 || dialect.password(selected) || !!selected.mapped;
  const tabs: [Tab, string][] = [
    ...(group ? [["members", "Members"] as [Tab, string]] : []),
    ...(attributes ? [["attributes", "Attributes"] as [Tab, string]] : []),
    ["memberOf", "Member of"],
    // A login has no privileges on the tables of one database.
    ...(selected.server ? [] : [["privileges", "Privileges"] as [Tab, string]]),
  ];
  const tab = stored && tabs.some(([id]) => id === stored) ? stored : tabs[0][0];
  const locked = selected.current ? "The account used by this connection cannot be deleted" : !selected.editable ? "This account cannot change this role" : null;

  return (
    <div className="udet">
      <div className="bar">
        <b className="mono">{label(selected.name)}</b>
        <span className="chip">{t(word.kind)}</span>
        <button className="btn bad sp" disabled={!!locked} title={locked ? t(locked) : undefined} onClick={onDrop}>
          {t(word.removing)}
        </button>
      </div>
      <div className="bar tabbar">
        {tabs.map(([id, title]) => (
          <button key={id} className={`tab ${tab === id ? "on" : ""}`} aria-pressed={tab === id} onClick={() => show(target, { tab: id })}>{t(title)}</button>
        ))}
      </div>
      {tab === "attributes" ? (
        <Attributes dialect={dialect} target={target} data={data} selected={selected} />
      ) : tab === "members" ? (
        <Members dialect={dialect} target={target} data={data} selected={selected} />
      ) : tab === "memberOf" ? (
        <MemberOf dialect={dialect} target={target} data={data} selected={selected} />
      ) : (
        <PrivilegesPane dialect={dialect} target={target} data={data} selected={selected} />
      )}
    </div>
  );
}

type PaneProps = Pick<Props, "target" | "data" | "selected" | "dialect">;

const useTarget = (target: Target) => useUsers((s) => s.targets[targetKey(target)]) ?? emptyUsers;

function Attributes({ target, data, selected, dialect }: PaneProps) {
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
    (selected.current && ["login", "superuser", "connect"].includes(flag) && selected[flag]);
  const flip = (flag: Flag) => {
    edit(target, selected.name, (d) => ({ ...d, [flag]: !selected[flag] }));
    // Turning login on or off moves the role between the two lists.
    if (flag === "login" && dialect.loginIsKind) show(target, { selected: selected.name, scope: null, tab: "attributes" });
  };
  const set = (field: "connectionLimit" | "validUntil" | "password", value: string) =>
    edit(target, selected.name, (d) => ({ ...d, [field]: value }));

  return (
    <div className="upane">
      {!selected.editable && <div className="mu">{t("This account cannot change this role")}</div>}
      {selected.mapped && <div className="mu">{t("Signs in with the login {0}.", label(selected.mapped))}</div>}
      {dialect.flags(selected).map(([flag, title, help, sql]) => (
        <label key={flag} className="uopt">
          <input type="checkbox" checked={selected[flag]} disabled={flagOff(flag)} onChange={() => flip(flag)} />
          <span><b>{t(title)}</b><small>{t(help)}</small></span>
          <code>{sql}</code>
        </label>
      ))}
      {(dialect.connectionLimit(selected) || dialect.validUntil) && (
        <div className="ufields">
          {dialect.connectionLimit(selected) && (
            <label>
              {t("Connection limit")}
              <input className="mono" type="number" min="-1" value={draft?.connectionLimit ?? selected.connectionLimit} disabled={off} onChange={(e) => set("connectionLimit", e.target.value)} />
              <small>{t("-1 means no limit")}</small>
            </label>
          )}
          {dialect.validUntil && (
            <label>
              {t("Expires on")}
              <input className="mono" type="date" value={selected.validUntil ?? ""} disabled={off} onChange={(e) => set("validUntil", e.target.value)} />
              <small>{t("Empty means it never expires")}</small>
            </label>
          )}
        </div>
      )}
      {dialect.password(selected) && (
        <div className="ufields">
          <label>
            {t("New password")}
            <input className="mono" type={visible ? "text" : "password"} autoComplete="new-password" placeholder={t("Unchanged")} value={draft?.password ?? ""} disabled={!selected.passwordEditable} onChange={(e) => set("password", e.target.value)} />
            <small>{t(dialect.passwordNote)}</small>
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

function Members({ target, data, selected, dialect }: PaneProps) {
  const t = useT();
  const { drafts } = useTarget(target);
  const edit = useUsers((s) => s.edit);
  const all = memberships(data, drafts);
  const count = all.filter((m) => m.group === selected.name).length;

  return (
    <div className="upane">
      <div className="mu">{count === 1 ? t("1 member") : t("{0} members", count)}</div>
      {allRoles(data, drafts)
        .filter((r) => !r.system && r.server === selected.server && r.name !== selected.name)
        .map((r) => {
          const found = all.find((m) => m.group === selected.name && m.member === r.name);
          const loop = !found && wouldLoop(all, r.name, selected.name);
          const help = loop
            ? t("This group is already a member of that role")
            : found && !found.inherits && found.admin
              ? t("Can manage it, without its privileges")
              : groupsOf(all, r.name).map(label).join(", ") || t(dialect.group === "role" ? "No roles" : "No groups");
          return (
            <label key={r.name} className="uopt">
              <input type="checkbox" checked={!!found} disabled={loop || !selected.grantable} onChange={() => edit(target, r.name, (d) => ({ ...d, groups: { ...d.groups, [selected.name]: !found } }))} />
              <span><b className="mono">{label(r.name)}</b><small>{help}</small></span>
              <code>{t(words(dialect, scopeOf(dialect, r)).kind)}</code>
            </label>
          );
        })}
    </div>
  );
}

/** The schema whose tables the screen shows, read when a pane first needs it. */
function useSchema(target: Target, wanted = true): Privileges | undefined {
  const { schema, schemas, loadError } = useTarget(target);
  const loadSchema = useUsers((s) => s.loadSchema);
  const found = schemas[schema];
  useEffect(() => {
    if (!wanted) return;
    if (!found && !loadError) void loadSchema(target, schema);
    // A database without the schema shows its first one.
    else if (found && !found.schemas.includes(schema) && found.schemas.length) void loadSchema(target, found.schemas[0]);
  }, [schema, found, loadError]);
  return found;
}

function MemberOf({ target, data, selected, dialect }: PaneProps) {
  const t = useT();
  const { drafts } = useTarget(target);
  const edit = useUsers((s) => s.edit);
  const privileges = useSchema(target, !selected.server);
  const all = memberships(data, drafts);
  const listed = allRoles(data, drafts).filter((r) => {
    if (r.name === selected.name || r.server !== selected.server) return false;
    // Users, and built-in roles of no use to give, only show when it already belongs to them.
    const offered = isGroup(dialect, r) && (!r.system || (dialect.systemGroups && label(r.name) !== "public"));
    return offered || data.memberships.some((m) => m.member === selected.name && m.group === r.name);
  });

  return (
    <div className="upane">
      <div className="mu">{t(dialect.group === "role" ? "Privileges granted to a role are inherited by its members." : "Privileges granted to a group are inherited by its members.")}</div>
      {listed.map((r) => {
        const found = all.find((m) => m.member === selected.name && m.group === r.name);
        const loop = !found && wouldLoop(all, selected.name, r.name);
        const granted = privileges ? PRIVILEGES.filter((p) => privileges.tables.some((table) => holds(privileges, drafts, r.name, table.name, p))).join(", ") : "";
        const help = loop ? t("Already a member of this role") : found && !found.inherits && found.admin ? t("Can manage it, without its privileges") : granted;
        return (
          <label key={r.name} className="uopt">
            <input type="checkbox" checked={!!found} disabled={loop || !r.grantable} onChange={() => edit(target, selected.name, (d) => ({ ...d, groups: { ...d.groups, [r.name]: !found } }))} />
            <span><b className="mono">{label(r.name)}</b><small>{help}</small></span>
          </label>
        );
      })}
    </div>
  );
}

function PrivilegesPane({ target, data, selected, dialect }: PaneProps) {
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
                const refused = denied(data, drafts, privileges, selected.name, table.name, p);
                const direct = !refused && holds(privileges, drafts, selected.name, table.name, p);
                const via = selected.superuser || refused ? null : inheritedFrom(data, drafts, privileges, selected.name, table.name, p, dialect.everyone);
                const touched = drafts[selected.name]?.privileges[privilegeKey(schema, table.name, p)] !== undefined;
                return (
                  <td key={p} className={touched ? "ch" : ""}>
                    <label>
                      <input
                        type="checkbox"
                        aria-label={t("{0} on {1}", p, table.name)}
                        checked={selected.superuser || direct || !!via}
                        disabled={selected.superuser || refused || !table.grantable.includes(p) || (!!via && !direct)}
                        onChange={() => set([[table.name, p, !direct]])}
                      />
                      <small className="mono">{refused ? t("denied") : direct ? "" : via}</small>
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
        {t(selected.superuser ? "A superuser has every privilege." : dialect.group === "role" ? "A name under a box says where the privilege comes from: a role, or a wider grant." : "A group name under a box means the privilege is inherited from it.")}
      </div>
    </div>
  );
}
