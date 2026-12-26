/** Users and groups of each database, with their pending edits. Nothing here is stored
 * on disk: the edits may hold passwords. */
import { create } from "zustand";
import { api, toDbError, type DbError, type Review, type Roles } from "../../ipc";
import { useApp } from "../../app/store";
import { dialectFor, type Scope } from "./dialect";
import { emptyDraft, prune, rebase, toEdits, without, type Draft, type Drafts, type Schemas } from "./model";

export type { Scope };
export type Tab = "members" | "attributes" | "memberOf" | "privileges";

export interface Target {
  connectionId: string;
  database: string;
}

export const targetKey = ({ connectionId, database }: Target) => JSON.stringify([connectionId, database]);

export interface UsersState {
  data: Roles | null;
  loadError: DbError | null;
  schemas: Schemas;
  schema: string;
  drafts: Drafts;
  /** `null` follows the selected role. */
  scope: Scope | null;
  selected: string | null;
  tab: Tab | null;
  filter: string;
  review: Review | null;
  applying: boolean;
  applyError: DbError | null;
}

export const emptyUsers: UsersState = {
  data: null,
  loadError: null,
  schemas: {},
  schema: "public",
  drafts: {},
  scope: null,
  selected: null,
  tab: null,
  filter: "",
  review: null,
  applying: false,
  applyError: null,
};

interface Users {
  targets: Record<string, UsersState>;
  show(target: Target, view: Partial<Pick<UsersState, "scope" | "selected" | "tab" | "filter">>): void;
  /** Reads the roles again, keeping the edits that still apply. */
  load(target: Target): Promise<void>;
  loadSchema(target: Target, schema: string): Promise<void>;
  /** Changes the pending edits of one role. It closes the review, whose SQL would be stale. */
  edit(target: Target, name: string, change: (draft: Draft) => Draft): void;
  discard(target: Target, name: string): void;
  openReview(target: Target): Promise<void>;
  closeReview(target: Target): void;
  /** Runs the reviewed statements. Says whether they were applied. */
  apply(target: Target): Promise<boolean>;
  /** Drops everything about a connection, pending edits included. */
  forget(connectionId: string): void;
}

const dialectOf = (target: Target) =>
  dialectFor(useApp.getState().connections.find((c) => c.id === target.connectionId)?.engine);

export const useUsers = create<Users>()((set, get) => {
  const read = (target: Target) => get().targets[targetKey(target)] ?? emptyUsers;
  const patch = (target: Target, change: Partial<UsersState>) =>
    set((s) => ({ targets: { ...s.targets, [targetKey(target)]: { ...read(target), ...change } } }));

  return {
    targets: {},
    show: (target, view) => patch(target, view),

    async load(target) {
      patch(target, { loadError: null });
      try {
        const data = await api.listRoles(target.connectionId);
        // The tables are read again too, so their versions match what is shown.
        const loaded = await Promise.all(
          Object.keys(read(target).schemas).map((schema) => api.rolePrivileges(target.connectionId, schema)),
        );
        const schemas = Object.fromEntries(loaded.map((p) => [p.schema, p]));
        patch(target, { data, schemas, drafts: rebase(dialectOf(target), data, schemas, read(target).drafts), review: null, applyError: null });
      } catch (error) {
        patch(target, { loadError: toDbError(error) });
      }
    },
    async loadSchema(target, schema) {
      patch(target, { schema, loadError: null });
      if (read(target).schemas[schema]) return;
      try {
        const found = await api.rolePrivileges(target.connectionId, schema);
        patch(target, { schemas: { ...read(target).schemas, [schema]: found } });
      } catch (error) {
        patch(target, { loadError: toDbError(error) });
      }
    },
    edit(target, name, change) {
      const { data, schemas, drafts, applying } = read(target);
      if (!data || applying) return;
      const next = prune(dialectOf(target), data, schemas, name, change(drafts[name] ?? emptyDraft));
      const { [name]: _, ...others } = drafts;
      patch(target, { drafts: next ? { ...others, [name]: next } : others, review: null, applyError: null });
    },
    discard(target, name) {
      patch(target, { drafts: without(read(target).drafts, name), review: null, selected: null });
    },
    async openReview(target) {
      const { data, schemas, drafts } = read(target);
      if (!data) return;
      patch(target, { applyError: null });
      try {
        const review = await api.previewRoleChanges(target.connectionId, {
          versions: Object.fromEntries(data.roles.map((r) => [r.name, r.version])),
          schemaVersions: Object.fromEntries(Object.values(schemas).map((p) => [p.schema, p.version])),
          edits: toEdits(drafts),
        });
        // Edited meanwhile: this SQL no longer says what is pending.
        if (read(target).drafts === drafts) patch(target, { review });
      } catch (error) {
        patch(target, { applyError: toDbError(error) });
      }
    },
    closeReview: (target) => patch(target, { review: null, applyError: null }),
    async apply(target) {
      const { review, applying } = read(target);
      if (!review?.token || applying) return false;
      patch(target, { applying: true, applyError: null });
      try {
        await api.applyRoleChanges(target.connectionId, review.token, null);
      } catch (error) {
        const failed = toDbError(error);
        patch(target, { applying: false, applyError: failed });
        // Part of it may stay: the screen reads what is there now, and keeps the rest.
        if (!review.atomic) {
          await get().load(target);
          patch(target, { applyError: failed });
        }
        return false;
      }
      patch(target, { applying: false, review: null, drafts: {} });
      await get().load(target);
      return true;
    },
    forget(connectionId) {
      set((s) => ({
        targets: Object.fromEntries(Object.entries(s.targets).filter(([key]) => JSON.parse(key)[0] !== connectionId)),
      }));
    },
  };
});
