import "./tauri/api";
import "./tauri/embedder";
import React from "react";
import ReactDOM from "react-dom/client";
import "@vscode/codicons/dist/codicon.css";
import "./fonts.css";
import App from "./App";
import { LocaleProvider } from "./i18n/LocaleContext";
import { SettingsProvider } from "./SettingsContext";

// xterm measures its cell width once at open(); D2Coding must be loaded before
// any terminal mounts, or Hangul cells are sized against the fallback font.
document.fonts.load('13px "D2Coding"').finally(() => {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <LocaleProvider>
        <SettingsProvider>
          <App />
        </SettingsProvider>
      </LocaleProvider>
    </React.StrictMode>,
  );
});
