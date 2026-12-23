/** The one way the app writes times and dates, so screens agree with each other. */

/** `14:05`, on a 24-hour clock in every language. */
export const clockTime = (at: number | Date, language: string) =>
  new Date(at).toLocaleTimeString(language, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });

/** `Dec 22`, with the year when it is not the year of `now`. */
export function shortDate(at: number | Date, language: string, now: number | Date = Date.now()) {
  const date = new Date(at);
  const year = date.getFullYear() === new Date(now).getFullYear() ? undefined : "numeric";
  return date.toLocaleDateString(language, { month: "short", day: "numeric", year });
}
