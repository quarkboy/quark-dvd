import { useCallback, useState } from "react";
import { FileBrowserProvider, useFileBrowser } from "../state/FileBrowserContext";
import { ProjectProvider, useProject } from "../state/ProjectContext";
import { AudioEncoderView } from "../views/AudioEncoderView";
import { EncoderView } from "../views/EncoderView";

type Mode = "video" | "audio";

function EncoderShell() {
  const { project, updateProject } = useProject();
  const { pick } = useFileBrowser();
  const [mode, setMode] = useState<Mode>("video");
  const [status, setStatus] = useState("");

  const browse = useCallback(
    (
      title: string,
      pickMode: "any" | "dir" | "file",
      initialPath: string,
      onPick: (path: string) => void
    ) => {
      void pick({ title, mode: pickMode, initialPath }).then((picked) => {
        if (picked) onPick(picked);
      });
    },
    [pick]
  );

  return (
    <div style={{ display: "grid", gridTemplateRows: "auto 1fr", height: "100vh" }}>
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark">
            <svg
              width="13"
              height="13"
              viewBox="0 0 24 24"
              fill="none"
              stroke="#fff"
              strokeWidth="2.5"
            >
              <circle cx="12" cy="12" r="9" />
              <circle cx="12" cy="12" r="2.5" fill="#fff" />
            </svg>
          </span>
          <span>QUARK ENCODER</span>
        </div>

        <div className="topbar-divider" />

        <div className="menu-actions" role="tablist" aria-label="Encoder stream type">
          <button
            role="tab"
            aria-selected={mode === "video"}
            className={mode === "video" ? "primary" : "menu-btn"}
            onClick={() => setMode("video")}
          >
            Video (MPEG-2)
          </button>
          <button
            role="tab"
            aria-selected={mode === "audio"}
            className={mode === "audio" ? "primary" : "menu-btn"}
            onClick={() => setMode("audio")}
          >
            Audio (AC-3 / LPCM / MP2)
          </button>
        </div>

        {status && (
          <div
            className="mono"
            style={{
              marginLeft: "auto",
              fontSize: 11.5,
              color: "var(--muted)",
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
              maxWidth: 420,
            }}
            title={status}
          >
            {status}
          </div>
        )}
      </header>

      <main className="main-scroll" style={{ padding: 16, overflowY: "auto" }}>
        <div style={{ maxWidth: 1100, margin: "0 auto" }}>
          <div style={{ display: mode === "video" ? "block" : "none" }}>
            <EncoderView
              project={project}
              standalone
              onChangeProject={(next) => updateProject(() => next)}
              onBrowse={browse}
              onStatus={setStatus}
            />
          </div>
          <div style={{ display: mode === "audio" ? "block" : "none" }}>
            <AudioEncoderView
              project={project}
              standalone
              onBrowse={(title, pickMode, initial, onPick) =>
                browse(title, pickMode, initial, onPick)
              }
            />
          </div>
        </div>
      </main>
    </div>
  );
}

export function EncoderApp() {
  return (
    <FileBrowserProvider>
      <ProjectProvider>
        <EncoderShell />
      </ProjectProvider>
    </FileBrowserProvider>
  );
}
