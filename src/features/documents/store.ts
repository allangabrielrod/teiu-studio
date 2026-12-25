/** The collection the documents screen shows. */
import { create } from "zustand";

export interface OpenCollection {
  connectionId: string;
  database: string;
  name: string;
  /** A view cannot be written. */
  view: boolean;
}

interface State {
  selected: OpenCollection | null;
  select(collection: OpenCollection): void;
}

export const useDocuments = create<State>((set) => ({
  selected: null,
  select: (selected) => set({ selected }),
}));
