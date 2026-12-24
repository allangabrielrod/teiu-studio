import { getCurrentWindow } from "@tauri-apps/api/window";
import { mascot } from "../theme";
import { isMac } from "./shortcuts";
import { useApp, useT } from "./store";
import { Art } from "../theme/Art";

/** macOS draws its own window buttons over the bar; elsewhere we draw the same ones. */
export function TitleBar({ title }: { title: string }) {
  const theme = useApp((s) => s.theme);
  const t = useT();
  return (
    <div className="titlebar" data-tauri-drag-region>
      {/* macOS draws its own window buttons over the bar; elsewhere we draw the same ones. */}
      {!isMac && (
        <span className="lights">
          <button style={{ background: "#FF5F57" }} title={t("Close")} aria-label={t("Close")} onClick={() => getCurrentWindow().close()} />
          <button style={{ background: "#FEBC2E" }} title={t("Minimize")} aria-label={t("Minimize")} onClick={() => getCurrentWindow().minimize()} />
          <button style={{ background: "#28C840" }} title={t("Maximize")} aria-label={t("Maximize")} onClick={() => getCurrentWindow().toggleMaximize()} />
        </span>
      )}
      <span className="tt">
        <Art svg={mascot(theme)} height={16} />
        {title}
      </span>
    </div>
  );
}
