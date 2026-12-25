import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import "../../src/tokens.css";
import "./app.css";
import App from "./App.tsx";
import { currentLanguage } from "./i18n.ts";
import { applyTheme } from "./storage.ts";
import { followViewport } from "./viewport.ts";

document.documentElement.lang = currentLanguage();
applyTheme();
followViewport();
createRoot(document.getElementById("root")!).render(<StrictMode><App /></StrictMode>);
