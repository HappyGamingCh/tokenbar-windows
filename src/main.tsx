import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { applyTheme, storedTheme } from "./theme";

async function main() {
  // Before the first paint; App reconciles it with the saved setting.
  applyTheme(storedTheme());
  if (import.meta.env.DEV && new URLSearchParams(location.search).has("mock")) {
    const { installMock } = await import("./mock");
    await installMock();
  }
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

main();
