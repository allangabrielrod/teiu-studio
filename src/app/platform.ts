import { isMac } from "./shortcuts";

export { isMac };

/** The prefix of a shortcut as the user reads it. */
export const modKey = isMac ? "⌘" : "Ctrl ";
