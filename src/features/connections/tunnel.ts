import type { Ssh } from "../../ipc";

/** The SSH fields as typed. */
export type SshDraft = Omit<Ssh, "port"> & { port: string };

export const sshDraft = (ssh?: Ssh | null): SshDraft =>
  ssh ? { ...ssh, port: String(ssh.port) } : { host: "", port: "22", user: "", method: "key", keyFile: "" };

export const tunnelSettings = (enabled: boolean, draft: SshDraft): Ssh | null =>
  enabled
    ? { host: draft.host.trim(), port: Number(draft.port), user: draft.user.trim(), method: draft.method, keyFile: draft.method === "key" ? draft.keyFile.trim() : "" }
    : null;

/** Blank on an existing connection means "keep the stored secret", sent as `null`. */
export const typedSecret = (id: string | null, typed: string) => (id && !typed ? null : typed);
