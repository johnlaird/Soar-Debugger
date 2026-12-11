import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { inTauri, offlineTransport, tauriTransport } from "./protocol";
import "./App.css";

// Outside the desktop app (for example `npm run dev` in a browser) there is
// no core; a later stage connects to soar-debug-server over a socket instead.
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App transport={inTauri() ? tauriTransport : offlineTransport} />
  </StrictMode>,
);
