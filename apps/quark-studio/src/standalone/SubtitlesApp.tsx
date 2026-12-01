import { useCallback, useRef } from "react";
import { FileBrowserProvider, useFileBrowser } from "../state/FileBrowserContext";
import { ProjectProvider, useProject } from "../state/ProjectContext";
import { SubpictureView } from "../views/SubpictureView";

function SubtitlesShell() {
  const { project, updateProject } = useProject();
  const { pick } = useFileBrowser();
  const guardRef = useRef<((action: () => void) => void) | null>(null);

  const browse = useCallback(
    (title: string, mode: "file" | "dir", initialPath: string, onPick: (path: string) => void) => {
      void pick({ title, mode, initialPath }).then((picked) => {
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
          <span>QUARK SUBTITLES</span>
        </div>

        <div className="topbar-divider" />

        <div style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 12 }}>
          <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
            <span style={{ color: "var(--muted)" }}>Standard</span>
            <select
              title="DVD-Video TV standard (determines raster height: 480 for NTSC, 576 for PAL)"
              value={project.settings.standard}
              onChange={(e) =>
                updateProject((prev) => ({
                  ...prev,
                  settings: {
                    ...prev.settings,
                    standard: e.target.value as "NTSC" | "PAL",
                  },
                }))
              }
            >
              <option value="NTSC">NTSC (720×480)</option>
              <option value="PAL">PAL (720×576)</option>
            </select>
          </label>
          <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
            <span style={{ color: "var(--muted)" }}>Aspect</span>
            <select
              title="Target DVD display aspect ratio for subtitle preview and placement"
              value={project.settings.aspect}
              onChange={(e) =>
                updateProject((prev) => ({
                  ...prev,
                  settings: {
                    ...prev.settings,
                    aspect: e.target.value as "16:9" | "4:3",
                  },
                }))
              }
            >
              <option value="16:9">16:9 Widescreen</option>
              <option value="4:3">4:3 Standard</option>
            </select>
          </label>
        </div>
      </header>

      <main className="main-scroll" style={{ padding: 16, overflowY: "auto" }}>
        <SubpictureView
          guard={guardRef}
          project={project}
          onChangeProject={(next) => updateProject(() => next)}
          onBrowse={browse}
        />
      </main>
    </div>
  );
}

export function SubtitlesApp() {
  return (
    <FileBrowserProvider>
      <ProjectProvider>
        <SubtitlesShell />
      </ProjectProvider>
    </FileBrowserProvider>
  );
}
