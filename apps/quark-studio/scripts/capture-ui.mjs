#!/usr/bin/env node
/**
 * Automated visual QA screenshot harness for Quark DVD Studio.
 *
 * Captures 1440x900 PNG screenshots of all 6 Studio workspaces (`?tab=...`)
 * into `apps/quark-studio/screenshots/` using any installed Chromium/Chrome/Edge
 * binary (no extra npm packages required).
 *
 * Usage:
 *   1. Start Vite:  npm run dev -- --port 5173
 *   2. Run capture: npm run capture-ui
 */

import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { resolve } from "node:path";

const PORT = 5179;
const BASE_URL = process.env.QUARK_UI_URL || `http://127.0.0.1:${PORT}`;
const OUT_DIR = resolve(process.cwd(), "screenshots");
const TABS = [
  { name: "flow", query: "tab=flow" },
  { name: "assets", query: "tab=assets" },
  { name: "menu", query: "tab=menu" },
  { name: "menu_preview", query: "tab=menu&mode=preview" },
  { name: "timeline", query: "tab=timeline" },
  { name: "vm", query: "tab=vm" },
  { name: "verify", query: "tab=verify" },
];

const CANDIDATE_BINS = [
  process.env.CHROME_BIN,
  "google-chrome",
  "google-chrome-stable",
  "chromium",
  "chromium-browser",
  "/mnt/c/Program Files/Google/Chrome/Application/chrome.exe",
  "/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
].filter(Boolean);

function findBrowser() {
  for (const bin of CANDIDATE_BINS) {
    if (bin.startsWith("/") && existsSync(bin)) return bin;
    try {
      execFileSync("which", [bin], { stdio: "ignore" });
      return bin;
    } catch {
      // continue
    }
  }
  return null;
}

const bin = findBrowser();
if (!bin) {
  console.error(
    "No Chrome/Chromium/Edge binary found.\n" +
      "Install Chromium (`sudo dnf install chromium` on Fedora) or set CHROME_BIN=/path/to/chrome."
  );
  process.exit(1);
}

mkdirSync(OUT_DIR, { recursive: true });
mkdirSync("/tmp/quark-chrome-profile", { recursive: true });
mkdirSync("/tmp/quark-xdg-config", { recursive: true });
mkdirSync("/tmp/quark-xdg-cache", { recursive: true });

// Spawn local Vite dev server for the duration of the screenshot run
const vite = spawn(
  resolve(process.cwd(), "node_modules/.bin/vite"),
  ["--port", String(PORT), "--host", "127.0.0.1", "--strictPort"],
  { stdio: "ignore" }
);

async function waitForServer(url, timeoutMs = 8000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(url);
      if (res.ok) return;
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Timed out waiting for ${url}`);
}

try {
  await waitForServer(BASE_URL);
  for (const tab of TABS) {
    const url = `${BASE_URL}/?${tab.query}`;
    const outPath = resolve(OUT_DIR, `${tab.name}.png`);
    console.log(`Capturing ${url} -> ${outPath}`);
    execFileSync(
      bin,
      [
        "--headless=new",
        "--disable-gpu",
        "--disable-dev-shm-usage",
        "--disable-crash-reporter",
        "--no-sandbox",
        "--user-data-dir=/tmp/quark-chrome-profile",
        "--window-size=1440,900",
        "--virtual-time-budget=2000",
        `--screenshot=${outPath}`,
        url,
      ],
      {
        stdio: "ignore",
        env: {
          ...process.env,
          HOME: "/tmp/quark-chrome-profile",
          XDG_CONFIG_HOME: "/tmp/quark-xdg-config",
          XDG_CACHE_HOME: "/tmp/quark-xdg-cache",
        },
      }
    );
  }
  console.log(`Done! Saved ${TABS.length} screenshots to ${OUT_DIR}`);
} finally {
  vite.kill("SIGTERM");
}
