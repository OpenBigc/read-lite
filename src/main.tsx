import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { setFetchImpl } from "./lib/http";

// Route API calls through the Tauri HTTP plugin (Rust side) so we're not
// subject to browser CORS when hitting OpenAI-compatible endpoints.
if ("__TAURI_INTERNALS__" in window) {
  import("@tauri-apps/plugin-http")
    .then(({ fetch }) => setFetchImpl(fetch as typeof globalThis.fetch))
    .catch(() => {
      /* fall back to the browser fetch */
    });
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
