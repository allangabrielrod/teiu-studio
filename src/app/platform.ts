import { isMac } from "./shortcuts";

export { isMac };
export const isLinux = navigator.userAgent.includes("Linux");

/** The prefix of a shortcut as the user reads it. */
export const modKey = isMac ? "⌘" : "Ctrl ";
