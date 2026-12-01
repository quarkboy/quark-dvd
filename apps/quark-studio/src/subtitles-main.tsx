import React from "react";
import ReactDOM from "react-dom/client";
import { SubtitlesApp } from "./standalone/SubtitlesApp";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <SubtitlesApp />
  </React.StrictMode>
);
