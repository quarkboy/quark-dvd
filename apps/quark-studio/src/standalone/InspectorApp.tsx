import { useState } from "react";
import { FileBrowserProvider, useFileBrowser } from "../state/FileBrowserContext";
import { ProjectProvider, useProject } from "../state/ProjectContext";
import { FlowGraphView } from "../views/FlowGraphView";
import { VerifierView } from "../views/VerifierView";
import { VmDebuggerView } from "../views/VmDebuggerView";

type Tab = "verify" | "vm" | "flow";

function InspectorShell() {
  const { project, updateProject } = useProject();
  const { pick } = useFileBrowser();
  const [tab, setTab] = useState<Tab>("verify");
  const [discPath, setDiscPath] = useState("");
  const [draft, setDraft] = useState("");

  const openIso = () => {
    void pick({
      title: "Open DVD-Video .ISO Image",
      mode: "file",
      initialPath: discPath || ".",
    }).then((picked) => {
      if (picked) {
        setDiscPath(picked);
        setDraft(picked);
      }
    });
  };

  const openFolder = () => {
    void pick({
      title: "Open VIDEO_TS Folder",
      mode: "dir",
      initialPath: discPath || ".",
    }).then((picked) => {
      if (picked) {
        setDiscPath(picked);
        setDraft(picked);
      }
    });
  };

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
          <span>QUARK DISC INSPECTOR</span>
        </div>

        <div className="topbar-divider" />

        <div className="menu-actions" role="tablist" aria-label="Inspector views">
          <button
            role="tab"
            aria-selected={tab === "verify"}
            className={tab === "verify" ? "primary" : "menu-btn"}
            onClick={() => setTab("verify")}
          >
            Verifier
          </button>
          <button
            role="tab"
            aria-selected={tab === "vm"}
            className={tab === "vm" ? "primary" : "menu-btn"}
            onClick={() => setTab("vm")}
          >
            VM Debugger
          </button>
          <button
            role="tab"
            aria-selected={tab === "flow"}
            className={tab === "flow" ? "primary" : "menu-btn"}
            onClick={() => setTab("flow")}
          >
            Disc Flow &amp; IFO
          </button>
        </div>

        <div className="path-bar">
          <div className="path-pill">
            <span className="path-pill-label">Disc</span>
            <input
              title="Path to a DVD-Video .iso or VIDEO_TS folder to inspect, verify, or debug"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onBlur={() => setDiscPath(draft.trim())}
              onKeyDown={(e) => {
                if (e.key === "Enter") setDiscPath(draft.trim());
              }}
              placeholder="/path/to/VIDEO_TS or disc.iso"
            />
            <button
              className="secondary"
              style={{ padding: "3px 8px", fontSize: 11 }}
              title="Open a DVD-Video .ISO or .IMG disc image"
              onClick={openIso}
            >
              ISO…
            </button>
            <button
              className="secondary"
              style={{ padding: "3px 8px", fontSize: 11 }}
              title="Open a VIDEO_TS disc folder"
              onClick={openFolder}
            >
              Folder…
            </button>
          </div>
        </div>
      </header>

      <main className="main-scroll" style={{ padding: 16, overflowY: "auto" }}>
        <div style={{ display: tab === "verify" ? "block" : "none" }}>
          <VerifierView discPath={discPath} />
        </div>
        <div style={{ display: tab === "vm" ? "block" : "none" }}>
          <VmDebuggerView discPath={discPath} />
        </div>
        <div style={{ display: tab === "flow" ? "block" : "none" }}>
          <FlowGraphView
            visible={tab === "flow"}
            discPath={discPath}
            project={project}
            onLocation={() => {}}
            onChange={(next) => updateProject(() => next)}
            onTestEnd={() => setTab("vm")}
            onTestRoute={() => setTab("vm")}
            onOpenIso={openIso}
            onOpenFolder={openFolder}
          />
        </div>
      </main>
    </div>
  );
}

export function InspectorApp() {
  return (
    <FileBrowserProvider>
      <ProjectProvider>
        <InspectorShell />
      </ProjectProvider>
    </FileBrowserProvider>
  );
}
