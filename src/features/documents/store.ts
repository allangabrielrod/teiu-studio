/** The collection the documents screen shows. */
import { create } from "zustand";
import type { FindQuery } from "../../ipc";

export interface OpenCollection {
  connectionId: string;
  database: string;
  name: string;
  /** A view cannot be written. */
  view: boolean;
  /** The find that is shown, or that was opened and waits for Find. */
  query?: FindQuery;
  /** Opened from the history or a saved query: nothing runs until Find. */
  pending?: boolean;
  /** The saved query it was opened from or saved as. */
  savedId?: string;
  /** Tells one opening from the next. */
  seq?: number;
}

interface State {
  selected: OpenCollection | null;
  /** Whether the save dialog is open for the find that is shown. */
  saving: boolean;
  select(collection: OpenCollection): void;
  /** Keeps what was asked, for the planner, saving and coming back. */
  applied(query: FindQuery): void;
  saved(savedId: string): void;
  setSaving(saving: boolean): void;
}

let seq = 0;

export const useDocuments = create<State>((set) => ({
  selected: null,
  saving: false,
  select: (collection) => set({ selected: { ...collection, seq: ++seq }, saving: false }),
  applied: (query) => set((s) => (s.selected ? { selected: { ...s.selected, query, pending: false } } : {})),
  saved: (savedId) => set((s) => (s.selected ? { selected: { ...s.selected, savedId }, saving: false } : {})),
  setSaving: (saving) => set({ saving }),
}));
