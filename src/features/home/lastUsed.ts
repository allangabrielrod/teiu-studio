/** When each connection was last used, in milliseconds since the Unix epoch. */
const KEY = "teiu-last-used";

export function readLastUsed(): Record<string, number> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {};
  } catch {
    return {};
  }
}

const write = (used: Record<string, number>) => localStorage.setItem(KEY, JSON.stringify(used));

export const markUsed = (connectionId: string) => write({ ...readLastUsed(), [connectionId]: Date.now() });

export function forgetUsed(connectionId: string) {
  const { [connectionId]: _, ...rest } = readLastUsed();
  write(rest);
}
