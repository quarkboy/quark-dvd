import React from "react";
import ReactDOM from "react-dom/client";
import { InspectorApp } from "./standalone/InspectorApp";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <InspectorApp />
  </React.StrictMode>
);
