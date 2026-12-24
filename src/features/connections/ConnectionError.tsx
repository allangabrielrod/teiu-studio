import { useT } from "../../app/store";
import type { DbError, HostKey } from "../../ipc";
import { errorDetail, errorMessage } from "../../app/errors";

interface Props {
  title: string;
  error: DbError;
  /** Whether the connection goes through an SSH tunnel. */
  tunneled: boolean;
  onTrust(hostKey: HostKey): void;
}

/** Why a connection failed: which side, and the host key to confirm if that is it. */
export function ConnectionError({ title, error, tunneled, onTrust }: Props) {
  const t = useT();
  const hostKey = error.hostKey;
  const database = tunneled && (error.kind === "connection" || error.kind === "sql");
  return (
    <div role="alert" className="err" style={{ maxWidth: 620 }}>
      <b>{title}</b>
      {error.kind === "ssh" && <div>{t("The SSH tunnel failed.")}</div>}
      {database && <div>{t("The database connection failed, through the SSH tunnel.")}</div>}
      <div className="mono" style={{ marginTop: 6 }}>{errorMessage(t, error)}</div>
      {error.hint && <div style={{ marginTop: 6 }}>{t(error.hint)}</div>}
      {error.kind === "ssh" && error.detail && <div className="mono" style={{ marginTop: 6 }}>{errorDetail(t, error)}</div>}
      {hostKey && (
        <>
          <div style={{ marginTop: 6 }}>{t("Trust it only if this fingerprint matches the one of {0}.", `${hostKey.host}:${hostKey.port}`)}</div>
          <div className="mono">{hostKey.fingerprint}</div>
          <button type="button" className="btn" style={{ marginTop: 8 }} onClick={() => onTrust(hostKey)}>{t("Trust this host key")}</button>
        </>
      )}
    </div>
  );
}
