export const RESULT_LIMIT = 9;

export interface Result {
  key: string;
  label: string;
  /** Translated, shown beside the label. */
  kind: string;
  open(): void;
}

/** The first results whose name or kind contains `text`. */
export function search(results: Result[], text: string): Result[] {
  const needle = text.trim().toLowerCase();
  return results.filter((r) => `${r.label} ${r.kind}`.toLowerCase().includes(needle)).slice(0, RESULT_LIMIT);
}
