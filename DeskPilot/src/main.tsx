import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import BrowserChromeApp from "./BrowserChromeApp";
import DesktopFxOverlay from "./DesktopFxOverlay";
import "./luminous.css";
import "./App.css";

document.documentElement.classList.add("dark");

const viewMode = new URLSearchParams(window.location.search).get("view") || "copilot";
document.documentElement.dataset.view = viewMode;

function RootRouter() {
  if (viewMode === "browser-chrome") {
    return <BrowserChromeApp />;
  }
  if (viewMode === "desktop-fx") {
    return <DesktopFxOverlay />;
  }
  return <App />;
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <RootRouter />
  </React.StrictMode>,
);
