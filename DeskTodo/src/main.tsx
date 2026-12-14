import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { initLuminousTheme } from "@desktoolkit/ui";
import "@desktoolkit/ui/styles/luminous.css";
import App from "./App";
import "./styles.css";

initLuminousTheme("indigo");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
