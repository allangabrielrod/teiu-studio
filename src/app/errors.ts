import type { DbError } from "../ipc";

type Translate = (key: string, ...args: (string | number)[]) => string;

/** The error's message in the interface's language; the server's own stays as it is. */
export const errorMessage = (t: Translate, error: DbError) => t(error.message, ...(error.args ?? []));

/** Only a detail the app wrote comes with arguments; anything else is shown as it came. */
export const errorDetail = (t: Translate, error: DbError) =>
  error.detail && error.detailArgs ? t(error.detail, ...error.detailArgs) : error.detail;
