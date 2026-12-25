import { useEffect, useState } from "react";
import { engineOf } from "../../app/engines";
import { errorMessage } from "../../app/errors";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import type { Role, Roles } from "../../ipc";
import { DropDialog } from "./DropDialog";
import { allRoles, type Drafts } from "./model";
import { NewRoleDialog } from "./NewRoleDialog";
import { ReviewPanel } from "./ReviewPanel";
import { RoleDetail } from "./RoleDetail";
import { emptyUsers, targetKey, useUsers, type Scope, type Target } from "./store";

/** The role the screen is on: the picked one if it is in the list, or else the first. */
function pick(roles: Role[], selected: string | null, scope: Scope) {
  const listed = roles.filter((r) => !r.system && r.login === (scope === "users"));
  return listed.find((r) => r.name === selected) ?? listed[0];
}

export function UsersScreen() {
  const t = useT();
  const active = useActive();
  const database = useDatabaseName();
  const connected = useApp((s) => !!active && !!s.connected[active.id]);
  if (!active || !connected) {
    return (
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          <div className="state"><span className="mu">{t("Not connected")}</span></div>
        </section>
      </main>
    );
  }
  const target = { connectionId: active.id, database };
  return <Screen key={targetKey(target)} target={target} engine={engineOf(active).name} />;
}

function Screen({ target, engine }: { target: Target; engine: string }) {
  const t = useT();
  const state = useUsers((s) => s.targets[targetKey(target)]) ?? emptyUsers;
  const { load, show, openReview, discard } = useUsers();
  const [adding, setAdding] = useState(false);
  const [dropping, setDropping] = useState<string | null>(null);
  const { data, drafts, filter } = state;

  useEffect(() => {
    void load(target);
    // The target is the same for as long as this component lives.
  }, []);

  const roles = data ? allRoles(data, drafts) : [];
  const wanted = roles.find((r) => r.name === state.selected);
  const scope = state.scope ?? (wanted && !wanted.login ? "groups" : "users");
  const groups = scope === "groups";
  const selected = pick(roles, state.selected, scope);
  const changes = Object.keys(drafts).length;
  const needle = filter.trim().toLowerCase();
  const scopeButton = (id: Scope, label: string) => (
    <button className={scope === id ? "on" : ""} aria-pressed={scope === id} onClick={() => show(target, { scope: id, selected: null, tab: null, filter: "" })}>
      {t(label)}
    </button>
  );
  const askDrop = (name: string) => (drafts[name]?.create ? discard(target, name) : setDropping(name));

  return (
    <main className="main">
      <section className="panel users">
        <div className="bar wrap">
          <b>{t("Users and permissions")}</b>
          <span className="mu mono">{target.database} · {engine}</span>
          <span className="gseg">
            {scopeButton("users", "Users")}
            {scopeButton("groups", "Groups")}
          </span>
          <button className="btn sp" disabled={!data?.canCreate} title={data && !data.canCreate ? t("This account cannot create users or groups") : undefined} onClick={() => setAdding(true)}>
            {t(groups ? "New group" : "New user")}
          </button>
          <button className="btn pri" disabled={!changes} onClick={() => void openReview(target)}>
            {changes === 0 ? t("Review changes") : changes === 1 ? t("Review 1 change") : t("Review {0} changes", changes)}
          </button>
        </div>
        {state.loadError && (
          <div className="note-line">
            <div className="err" role="alert">
              <div className="mono">{errorMessage(t, state.loadError)}</div>
              <button className="btn" onClick={() => void load(target)}>{t("Reload")}</button>
            </div>
          </div>
        )}
        {!state.review && state.applyError && (
          <div className="note-line">
            <div className="err" role="alert">
              <div className="mono">{errorMessage(t, state.applyError)}</div>
              <button className="btn" onClick={() => void load(target)}>{t("Reload")}</button>
            </div>
          </div>
        )}
        {data ? (
          <div className="ubody">
            <div className="ulist">
              <input aria-label={t(groups ? "Filter groups" : "Filter users")} placeholder={t(groups ? "Filter groups" : "Filter users")} value={filter} onChange={(e) => show(target, { filter: e.target.value })} />
              <div className="ucap">{t(groups ? "Groups" : "Users")}</div>
              {roles
                .filter((r) => !r.system && r.login !== groups && r.name.toLowerCase().includes(needle))
                .map((r) => (
                  <RoleRow key={r.name} role={r} tag={tagOf(data, drafts, r)} on={r.name === selected?.name} onPick={() => show(target, { selected: r.name, scope })} />
                ))}
            </div>
            {selected && <RoleDetail key={selected.name} target={target} data={data} selected={selected} scope={scope} onDrop={() => askDrop(selected.name)} />}
          </div>
        ) : (
          !state.loadError && <div className="state"><span className="spin small" /></div>
        )}
        {state.review && <ReviewPanel target={target} />}
        {adding && data && <NewRoleDialog target={target} data={data} group={groups} onClose={() => setAdding(false)} />}
        {dropping && data && <DropDialog target={target} data={data} name={dropping} group={groups} onClose={() => setDropping(null)} />}
      </section>
    </main>
  );
}

const tagOf = (data: Roles, drafts: Drafts, r: Role) =>
  !data.roles.some((base) => base.name === r.name) ? "new" : drafts[r.name] ? "edited" : r.superuser ? "superuser" : null;

function RoleRow({ role, tag, on, onPick }: { role: Role; tag: string | null; on: boolean; onPick(): void }) {
  const t = useT();
  return (
    <button className={`urow ${on ? "on" : ""}`} aria-pressed={on} onClick={onPick}>
      <span className="ic i-role" aria-hidden="true" />
      <span className="mono">{role.name}</span>
      {tag && <span className="chip">{t(tag)}</span>}
    </button>
  );
}
