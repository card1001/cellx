import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { loadLists } from "./customLists";
import { loadLocale, savedLocale } from "./i18n";
import "./styles.css";

// Outside the app (a plain browser) there is no core to give them to.
loadLists().catch(() => {});

const show = () =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );

const locale = savedLocale();
if (locale === "ko-KR") show();
else loadLocale(locale).then(show, show);
