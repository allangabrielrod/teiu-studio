export const isMac = navigator.userAgent.includes("Mac");

/** The prefix of a shortcut as the user reads it. */
export const modKey = isMac ? "⌘" : "Ctrl ";
