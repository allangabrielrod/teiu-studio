/** What the profiler has seen. It lives outside the screen, so leaving it keeps the data. */
import { create } from "zustand";
import { api, toDbError, type DbError, type StatsSnapshot } from "../../ipc";
import { CHART_MINUTES, sample, type Sample } from "./profiler";

export const POLL_MS = 10_000;
/** Snapshots further apart are not a sample: the work between them has no known minute. */
const MAX_SPAN_MS = POLL_MS * 2.5;

type Ready = Extract<StatsSnapshot, { status: "ready" }>;
interface Taken { at: number; data: Ready }

interface State {
  /** The server and database the data belongs to. */
  target: string;
  /** The database asked for by name, for MongoDB, whose session is on none. */
  database: string | null;
  snapshot: StatsSnapshot | null;
  error: DbError | null;
  /** The last ready snapshot, which the next one is compared with. */
  previous: Taken | null;
  samples: Sample[];
  paused: boolean;
  /** A recorded session is what happened between two snapshots; `end` is set by Stop. */
  recording: { start: Taken; end: Taken | null } | null;

  /** Forgets everything if the data belongs to another target. */
  watch(target: string, database?: string): void;
  /** Takes a snapshot. Resolves with it when it is ready and still wanted. */
  poll(connectionId: string): Promise<Taken | null>;
  setPaused(paused: boolean): void;
  record(connectionId: string): Promise<void>;
  stop(connectionId: string): Promise<void>;
  discard(): void;
}

const empty = { snapshot: null, error: null, previous: null, samples: [], paused: false, recording: null };

export const useProfiler = create<State>()((set, get) => ({
  target: "",
  database: null,
  ...empty,

  watch(target, database) {
    if (target !== get().target) set({ target, database: database ?? null, ...empty });
  },
  async poll(connectionId) {
    const { target, database } = get();
    try {
      const snapshot = await (database ? api.documentStatistics(connectionId, database) : api.profileSnapshot(connectionId));
      if (get().target !== target) return null;
      if (snapshot.status !== "ready") {
        set({ snapshot, error: null, previous: null });
        return null;
      }
      const taken = { at: Date.now(), data: snapshot };
      set((s) => {
        const span = s.previous ? taken.at - s.previous.at : 0;
        const samples =
          s.previous && span > 0 && span <= MAX_SPAN_MS
            ? [...s.samples, sample(s.previous.data.statements, snapshot.statements, taken.at, span)]
            : s.samples;
        return { snapshot, error: null, previous: taken, samples: samples.filter((x) => taken.at - x.at < CHART_MINUTES * 60_000) };
      });
      return taken;
    } catch (error) {
      if (get().target === target) set({ error: toDbError(error) });
      return null;
    }
  },
  // What runs during a pause is not sampled, so the next snapshot starts over.
  setPaused: (paused) => set(paused ? { paused, previous: null } : { paused }),
  async record(connectionId) {
    const start = await get().poll(connectionId);
    if (start) set({ recording: { start, end: null } });
  },
  async stop(connectionId) {
    const end = await get().poll(connectionId);
    set((s) => (end && s.recording ? { recording: { ...s.recording, end } } : {}));
  },
  discard: () => set({ recording: null }),
}));
