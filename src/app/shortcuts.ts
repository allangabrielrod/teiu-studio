/** macOS shows and listens to ⌘; Windows and Linux use Ctrl. */
export const isMac = navigator.userAgent.includes("Mac");

export interface Shortcut {
  /** English keys for `t()`. */
  name: string;
  help: string;
  /** Pressed together with ⌘ or Ctrl. */
  key: string;
  /** Set once the shortcut works. */
  ready?: boolean;
}

export const shortcuts: Shortcut[] = [
  { name: "Command search", help: "From any screen", key: "K", ready: true },
  { name: "Run query", help: "The whole editor or the selection", key: "Enter", ready: true },
  { name: "Explain query", help: "Open the query planner", key: "E", ready: true },
  { name: "Save query", help: "Add it to your saved queries", key: "S", ready: true },
  { name: "Format query", help: "Tidy indentation and keywords", key: "Shift F", ready: true },
  { name: "New query tab", help: "On the current connection", key: "T", ready: true },
  { name: "Settings", help: "This screen", key: ",", ready: true },
];

export const keyLabel = (key: string, mac = isMac) => `${mac ? "⌘" : "Ctrl"} ${key}`;

type KeyPress = Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "shiftKey" | "altKey">;

const pressed = (e: KeyPress, key: string, mac: boolean) =>
  e.key.toLowerCase() === key && (mac ? e.metaKey : e.ctrlKey) && !e.shiftKey && !e.altKey;

export const opensSearch = (e: KeyPress, mac = isMac) => pressed(e, "k", mac);

export const opensSettings = (e: KeyPress, mac = isMac) => pressed(e, ",", mac);

export const opensNewTab = (e: KeyPress, mac = isMac) => pressed(e, "t", mac);

export const savesQuery = (e: KeyPress, mac = isMac) => pressed(e, "s", mac);
