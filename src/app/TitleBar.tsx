import { getCurrentWindow } from "@tauri-apps/api/window";
import { mascot } from "../theme";
import { useApp } from "./store";

/** macOS draws its own window buttons over the bar; elsewhere we draw the same ones. */
const isMac = navigator.userAgent.includes("Mac");

export function TitleBar({ title }: { title: string }) {
  const theme = useApp((s) => s.theme);
  return (
    <div className="titlebar" data-tauri-drag-region>
      {!isMac && (
        <span className="lights">
          <button style={{ background: "#FF5F57" }} title="Close" aria-label="Close" onClick={() => getCurrentWindow().close()} />
          <button style={{ background: "#FEBC2E" }} title="Minimize" aria-label="Minimize" onClick={() => getCurrentWindow().minimize()} />
          <button style={{ background: "#28C840" }} title="Maximize" aria-label="Maximize" onClick={() => getCurrentWindow().toggleMaximize()} />
        </span>
      )}
      <span className="tt">
        <img src={mascot(theme)} alt="" style={{ height: 16, imageRendering: "pixelated" }} />
        {title}
      </span>
    </div>
  );
}
