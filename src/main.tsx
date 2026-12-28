import "@fontsource/arimo/400.css";
import "@fontsource/arimo/700.css";
import "@fontsource/fira-code/400.css";
import "@fontsource/fira-code/500.css";
import "@fontsource/fira-code/700.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "@fontsource/jetbrains-mono/700.css";
import "@fontsource/jetbrains-mono/800.css";
import "@fontsource/source-code-pro/400.css";
import "@fontsource/source-code-pro/500.css";
import "@fontsource/source-code-pro/700.css";
import "@fontsource/source-code-pro/800.css";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "@fontsource/ibm-plex-mono/700.css";
import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./app/App";
import { useApp } from "./app/store";
import { applyFont } from "./features/settings/font";
import { usePreferences } from "./features/settings/preferences";
import { loadArt, themeCss } from "./theme";
import "./theme/design.css";
import "./theme/app.css";
import "./theme/rtl.css";

const style = document.createElement("style");
style.textContent = themeCss();
document.head.append(style);

applyFont(usePreferences.getState().values);
usePreferences.subscribe((s) => applyFont(s.values));

// The first frame already has the mascot.
void loadArt(useApp.getState().theme).then(() =>
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  ),
);
