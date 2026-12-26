import type { ServerFeature, ServerInfo } from "../ipc";

type Translate = (key: string, ...args: (string | number)[]) => string;

/** Why this server cannot do `feature`, or nothing when it can. */
export function missingFeature(t: Translate, server: ServerInfo | null | undefined, feature: ServerFeature): string | undefined {
  const missing = server?.missing.find((m) => m.feature === feature);
  if (!server || !missing) return;
  if (!missing.needs) return t("Not available for {0}: it is not supported", server.name);
  return t("{0} or later is needed. This server is {1}.", missing.needs, server.name);
}

/** What to warn about on connecting, as a message and its arguments. */
export function serverWarning(server: ServerInfo | null | undefined): [message: string, ...args: string[]] | undefined {
  if (server?.support === "older") return ["{0} is older than {1}, the oldest supported version", server.name, server.oldest];
  if (server?.support === "other") return ["{0} is not supported. Some things may not work.", server.name];
}
