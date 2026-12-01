import React from "react";
import ReactDOM from "react-dom/client";
import { EncoderApp } from "./standalone/EncoderApp";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <EncoderApp />
  </React.StrictMode>
);
