import { useApp, useT } from "../../app/store";

/** Switches a key-value workspace between its keys and the command console. */
export function KeyViews() {
  const t = useT();
  const console = useApp((s) => s.keyConsole);
  const show = useApp((s) => s.showKeyConsole);
  return (
    <>
      <button className={`tab ${console ? "" : "on"}`} aria-pressed={!console} onClick={() => show(false)}>{t("Keys")}</button>
      <button className={`tab ${console ? "on" : ""}`} aria-pressed={console} onClick={() => show(true)}>{t("Console")}</button>
    </>
  );
}
