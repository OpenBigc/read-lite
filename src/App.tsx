// Window router: a single frontend bundle serves both the popup and settings
// windows, distinguished by the `window` query param set in tauri.conf.json.

import { Popup } from "./windows/Popup";
import { Settings } from "./windows/Settings";
import "./App.css";

function currentWindow(): "popup" | "settings" {
  const params = new URLSearchParams(window.location.search);
  return params.get("window") === "settings" ? "settings" : "popup";
}

export default function App() {
  return currentWindow() === "settings" ? <Settings /> : <Popup />;
}
