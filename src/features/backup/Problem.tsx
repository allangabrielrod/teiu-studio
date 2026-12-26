import { useT } from "../../app/store";
import { errorDetail, errorMessage } from "../../app/errors";
import type { DbError } from "../../ipc";

export function Problem({ error }: { error: DbError }) {
  const t = useT();
  return (
    <div className="err" role="alert" style={{ flex: "none" }}>
      <b>{errorMessage(t, error)}</b>
      {error.detail && <div className="mono" style={{ whiteSpace: "pre-wrap" }}>{errorDetail(t, error)}</div>}
      {error.hint && <div>{t(error.hint)}</div>}
    </div>
  );
}
