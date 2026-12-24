import "@fontsource/arimo/400.css";
import "@fontsource/arimo/700.css";
import "@fontsource/fira-code/400.css";
import "@fontsource/fira-code/500.css";
import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./app/App";
import { useApp } from "./app/store";
import { loadArt, themeCss } from "./theme";
import "./theme/design.css";
import "./theme/app.css";

const style = document.createElement("style");
style.textContent = themeCss();
document.head.append(style);

// The first frame already has the mascot.
void loadArt(useApp.getState().theme).then(() =>
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  ),
);
