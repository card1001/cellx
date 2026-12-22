import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { loadLists } from "./customLists";
import "./styles.css";

// Outside the app (a plain browser) there is no core to give them to.
loadLists().catch(() => {});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
