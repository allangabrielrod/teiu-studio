import type { IntegrationChoices, SystemIntegration } from "../../ipc";

export interface Option {
  key: keyof IntegrationChoices;
  /** English keys for `t()`. */
  name: string;
  help: string;
  /** The package did it, so there is nothing to choose. */
  fixed: boolean;
}

export function options(kind: SystemIntegration["kind"]): Option[] {
  const packaged = kind === "package";
  return [
    { key: "defaultApp", name: "Open .sql files with Teiú Studio", help: "Sets it as your default app for this file type.", fixed: false },
    { key: "openWith", name: "Show in “Open with”", help: packaged ? "The installed package already does this." : "Right-click a .sql file in your file manager.", fixed: packaged },
    { key: "menu", name: "Add to the applications menu", help: "For the AppImage. The .deb and .rpm already do this.", fixed: packaged },
  ];
}

/** The default app is one of those "Open with" offers, so the two move together. */
export function choose(choices: IntegrationChoices, key: keyof IntegrationChoices, on: boolean): IntegrationChoices {
  const next = { ...choices, [key]: on };
  if (key === "defaultApp" && on) next.openWith = true;
  if (key === "openWith" && !on) next.defaultApp = false;
  return next;
}
