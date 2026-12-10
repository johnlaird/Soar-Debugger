import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { inTauri, tauriTransport, type Transport } from "./protocol";
import "./App.css";

// Outside the desktop app (for example `npm run dev` in a browser) there is no
// core yet; a later stage connects to soar-debug-server over a socket instead.
const offline: Transport = async () => {
  throw new Error("not connected to a debugger core");
};

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App transport={inTauri() ? tauriTransport : offline} />
  </StrictMode>,
);
