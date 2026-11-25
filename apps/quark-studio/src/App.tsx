import { useState } from "react";
import {
  DEFAULT_PROJECT,
  QuarkProject,
  loadProjectFile,
  saveProjectFile,
} from "./api/quark";
import { FileBrowserModal } from "./components/FileBrowserModal";
import { AssetLibraryView } from "./views/AssetLibraryView";
import { EncoderView } from "./views/EncoderView";
import { FlowGraphView } from "./views/FlowGraphView";
import { MenuDesignerView } from "./views/MenuDesignerView";
import { TimelineView } from "./views/TimelineView";
import { VmDebuggerView } from "./views/VmDebuggerView";
import { VerifierView } from "./views/VerifierView";

type TabId = "flow" | "assets" | "encoder" | "menu" | "timeline" | "vm" | "verify";

interface NavDef {
  id: TabId;
  label: string;
  section: "Author" | "Analyze";
  icon: JSX.Element;
}

const NAV_ITEMS: NavDef[] = [
  {
    id: "flow",
    label: "Navigation Graph",
    section: "Author",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <rect x="3" y="3" width="6" height="6" rx="1" />
        <rect x="15" y="3" width="6" height="6" rx="1" />
        <rect x="15" y="15" width="6" height="6" rx="1" />
        <path d="M9 6h6M18 9v6M6 9v9h9" />
      </svg>
    ),
  },
  {
    id: "assets",
    label: "Asset Library",
    section: "Author",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
      </svg>
    ),
  },
  {
    id: "encoder",
    label: "MPEG-2 Encoder",
    section: "Author",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <rect x="2" y="4" width="20" height="16" rx="2" />
        <path d="M7 4v16M17 4v16M2 9h5M17 9h5M2 15h5M17 15h5" />
      </svg>
    ),
  },
  {
    id: "menu",
    label: "Menu & SPU",
    section: "Author",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <rect x="3" y="4" width="18" height="16" rx="2" />
        <rect x="7" y="8" width="10" height="3" rx="1" />
        <rect x="7" y="13" width="10" height="3" rx="1" />
      </svg>
    ),
  },
  {
    id: "timeline",
    label: "Titles & Build",
    section: "Author",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <rect x="2" y="5" width="20" height="14" rx="2" />
        <path d="M2 10h20M7 5v14M17 5v14" />
      </svg>
    ),
  },
  {
    id: "vm",
    label: "VM Debugger",
    section: "Analyze",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <polyline points="4 17 10 11 4 5" />
        <line x1="12" y1="19" x2="20" y2="19" />
      </svg>
    ),
  },
  {
    id: "verify",
    label: "Verifier",
    section: "Analyze",
    icon: (
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
        <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
        <path d="m9 12 2 2 4-4" />
      </svg>
    ),
  },
];

interface BrowserRequest {
  title: string;
  mode: "any" | "dir" | "file";
  initialPath: string;
  onSelect: (path: string) => void;
}

export function App() {
  const initialTab = (() => {
    const param = new URLSearchParams(window.location.search).get("tab");
    if (param && ["flow", "assets", "encoder", "menu", "timeline", "vm", "verify"].includes(param)) {
      return param as TabId;
    }
    return "flow";
  })();
  const [activeTab, setActiveTab] = useState<TabId>(initialTab);
  const [discPath, setDiscPath] = useState<string>("./VIDEO_TS");
  const [projectPath, setProjectPath] = useState<string>("./project.quark.json");
  const [project, setProject] = useState<QuarkProject>(DEFAULT_PROJECT);
  const [statusMsg, setStatusMsg] = useState<string>("Ready");
  const [browser, setBrowser] = useState<BrowserRequest | null>(null);

  const openBrowser = (
    title: string,
    mode: "any" | "dir" | "file",
    initialPath: string,
    onSelect: (path: string) => void
  ) => {
    setBrowser({ title, mode, initialPath, onSelect });
  };

  const handleNewProject = () => {
    setProject(structuredClone(DEFAULT_PROJECT));
    setStatusMsg("Created new DVD-Video project");
  };

  const handleSaveProject = async () => {
    try {
      await saveProjectFile(projectPath, project);
      setStatusMsg(`Saved ${projectPath}`);
    } catch (e) {
      setStatusMsg(`Save failed: ${String(e)}`);
    }
  };

  const handleLoadProject = () => {
    openBrowser("Open Quark Project (.quark.json)", "file", projectPath, async (picked) => {
      setBrowser(null);
      try {
        const loaded = await loadProjectFile(picked);
        setProjectPath(picked);
        setProject(loaded);
        setStatusMsg(`Loaded ${picked}`);
      } catch (e) {
        setStatusMsg(`Load failed: ${String(e)}`);
      }
    });
  };

  return (
    <div className="studio-shell">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth="2.5">
              <circle cx="12" cy="12" r="9" />
              <circle cx="12" cy="12" r="2.5" fill="#fff" />
            </svg>
          </span>
          <span>QUARK DVD STUDIO</span>
        </div>

        <div className="topbar-divider" />

        <div className="menu-actions">
          <button className="menu-btn" onClick={handleNewProject}>
            New
          </button>
          <button className="menu-btn" onClick={handleLoadProject}>
            Open Project…
          </button>
          <button className="menu-btn" onClick={handleSaveProject} title={projectPath}>
            Save Project
          </button>
          <button className="menu-btn" onClick={() => setActiveTab("timeline")}>
            Build Disc
          </button>
        </div>

        <div className="path-bar">
          <div className="path-pill">
            <span className="path-pill-label">Active Disc / ISO</span>
            <input
              value={discPath}
              onChange={(e) => setDiscPath(e.target.value)}
              placeholder="/path/to/VIDEO_TS or disc.iso"
            />
            <button
              className="secondary"
              style={{ padding: "3px 8px", fontSize: 11 }}
              onClick={() =>
                openBrowser("Select VIDEO_TS Folder or .ISO Image", "any", discPath, (picked) => {
                  setDiscPath(picked);
                  setBrowser(null);
                  setStatusMsg(`Loaded disc source: ${picked}`);
                })
              }
            >
              Browse…
            </button>
          </div>
        </div>
      </header>

      <div className="studio-body">
        <aside className="sidebar">
          <div className="sidebar-section">Authoring</div>
          {NAV_ITEMS.filter((n) => n.section === "Author").map((item) => (
            <button
              key={item.id}
              className={`nav-item ${activeTab === item.id ? "active" : ""}`}
              onClick={() => setActiveTab(item.id)}
              title={item.label}
            >
              {item.icon}
              <span>{item.label}</span>
            </button>
          ))}

          <div className="sidebar-section" style={{ marginTop: 8 }}>
            Simulation &amp; QC
          </div>
          {NAV_ITEMS.filter((n) => n.section === "Analyze").map((item) => (
            <button
              key={item.id}
              className={`nav-item ${activeTab === item.id ? "active" : ""}`}
              onClick={() => setActiveTab(item.id)}
              title={item.label}
            >
              {item.icon}
              <span>{item.label}</span>
            </button>
          ))}

          <div className="sidebar-footer mono">
            <div style={{ color: "var(--text)", fontWeight: 600, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {project.meta.name}
            </div>
            <div>
              {project.settings.standard} · {project.settings.aspect} · {project.settings.targetMedia}
            </div>
            <div>
              {project.menus.length} menu(s) · {project.titles.length} title(s) · {project.assets.length} asset(s)
            </div>
          </div>
        </aside>

        <main className="workspace">
          {activeTab === "flow" && <FlowGraphView discPath={discPath} />}
          {activeTab === "assets" && (
            <AssetLibraryView
              project={project}
              onChangeProject={setProject}
              onBrowse={(title, mode, initialPath, onPick) =>
                openBrowser(title, mode, initialPath, (picked) => {
                  onPick(picked);
                  setBrowser(null);
                })
              }
            />
          )}
          {activeTab === "encoder" && (
            <EncoderView
              project={project}
              onChangeProject={setProject}
              onBrowse={(title, mode, initialPath, onPick) =>
                openBrowser(title, mode, initialPath, (picked) => {
                  onPick(picked);
                  setBrowser(null);
                })
              }
              onStatus={setStatusMsg}
            />
          )}
          {activeTab === "menu" && (
            <MenuDesignerView
              discPath={discPath}
              project={project}
              onChangeProject={setProject}
              onBrowse={(title, mode, initialPath, onPick) =>
                openBrowser(title, mode, initialPath, (picked) => {
                  onPick(picked);
                  setBrowser(null);
                })
              }
            />
          )}
          {activeTab === "timeline" && (
            <TimelineView
              discPath={discPath}
              project={project}
              onChangeProject={setProject}
              onBrowse={(title, mode, initialPath, onPick) =>
                openBrowser(title, mode, initialPath, (picked) => {
                  onPick(picked);
                  setBrowser(null);
                })
              }
              onOpenBuiltDisc={(path) => {
                setDiscPath(path);
                setActiveTab("verify");
                setStatusMsg(`Opened built disc: ${path}`);
              }}
            />
          )}
          {activeTab === "vm" && <VmDebuggerView discPath={discPath} />}
          {activeTab === "verify" && <VerifierView discPath={discPath} />}
        </main>
      </div>

      <footer className="statusbar">
        <div className="statusbar-group">
          <span>
            <span className="status-dot" />
            {statusMsg}
          </span>
        </div>
        <div className="statusbar-group">
          <span>VOL: {project.settings.volumeId}</span>
          <span>{project.settings.standard} {project.settings.aspect}</span>
          <span>DVD-Video Spec 1.1</span>
        </div>
      </footer>

      {browser && (
        <FileBrowserModal
          title={browser.title}
          mode={browser.mode}
          initialPath={browser.initialPath}
          onSelect={browser.onSelect}
          onClose={() => setBrowser(null)}
        />
      )}
    </div>
  );
}
