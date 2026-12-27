/** The editor's tabs on disk, for the restart of an update. What touches the file waits
 * for what came before, so an older text never lands on a newer one. */
import { useApp } from "../../app/store";
import { api } from "../../ipc";

/** How long typing has to pause before the tabs are written. */
export const PAUSE = 500;

let queue: Promise<unknown> = Promise.resolve();
function inOrder(step: () => Promise<void>): Promise<void> {
  const done = queue.then(step);
  queue = done.catch(() => {});
  return done;
}

let timer: ReturnType<typeof setTimeout> | null = null;
let stop: (() => void) | null = null;

function forgetTimer() {
  if (timer) clearTimeout(timer);
  timer = null;
}

export function saveTabs(): Promise<void> {
  forgetTimer();
  return inOrder(() => {
    const { tabs, tabId } = useApp.getState();
    return api.saveSession({ tabs, tabId });
  });
}

/** Writes at once what is waiting for a pause. */
function flush() {
  if (timer) void saveTabs().catch(() => {});
}

/** What comes just before quitting: a click, a shortcut's modifier key, leaving the window. */
const SIGNS = ["pointerdown", "blur", "pagehide"] as const;
const onKey = (e: KeyboardEvent) => {
  if (["Meta", "Control", "Alt"].includes(e.key)) flush();
};

/** Saves the tabs as they change, until they are dropped. */
export function keepTabs() {
  stop?.();
  const unsubscribe = useApp.subscribe((s, before) => {
    if (s.tabs === before.tabs && s.tabId === before.tabId) return;
    forgetTimer();
    timer = setTimeout(flush, PAUSE);
  });
  const target = typeof window === "undefined" ? null : window;
  SIGNS.forEach((sign) => target?.addEventListener(sign, flush, true));
  target?.addEventListener("keydown", onKey, true);
  stop = () => {
    unsubscribe();
    SIGNS.forEach((sign) => target?.removeEventListener(sign, flush, true));
    target?.removeEventListener("keydown", onKey, true);
  };
}

/** Stops saving the tabs and removes what was saved. */
export function dropTabs(): Promise<void> {
  stop?.();
  stop = null;
  forgetTimer();
  return inOrder(() => api.clearSession()).catch(() => {});
}
