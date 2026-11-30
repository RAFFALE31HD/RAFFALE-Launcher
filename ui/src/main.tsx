import "./styles/tokens.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import i18n from "./i18n";

const container = document.getElementById("root");
if (container === null) {
  throw new Error("Root element #root not found");
}

document.documentElement.lang = i18n.language;

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
