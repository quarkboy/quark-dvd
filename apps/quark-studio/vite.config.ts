import { resolve } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    rollupOptions: {
      input: {
        studio: resolve(__dirname, "index.html"),
        encoder: resolve(__dirname, "encoder.html"),
        subtitles: resolve(__dirname, "subtitles.html"),
        inspector: resolve(__dirname, "inspector.html"),
      },
    },
  },
});
