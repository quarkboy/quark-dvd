import { useEffect, useState } from "react";
import {
  DEFAULT_PROJECT,
  type ProjectTemplateInfo,
  getDefaultPaths,
  importDisc,
  listTemplates,
  loadProjectFile,
  loadTemplate,
  saveProjectFile,
} from "./api/quark";
import { FileBrowserProvider, useFileBrowser } from "./state/FileBrowserContext";
import { ProjectProvider, useProject } from "./state/ProjectContext";
import { ErrorBanner, Modal } from "./ui/primitives";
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

export function App() {
  return (
    <ProjectProvider>
      <FileBrowserProvider>
        <StudioShell />
      </FileBrowserProvider>
    </ProjectProvider>
  );
}

function StudioShell() {
  const initialTab = (() => {
    const param = new URLSearchParams(window.location.search).get("tab");
    if (param && ["flow", "assets", "encoder", "menu", "timeline", "vm", "verify"].includes(param)) {
      return param as TabId;
    }
    return "flow";
  })();
  const { project, dirty, setProject, updateProject, replaceProject, markClean } = useProject();
  const { pick } = useFileBrowser();
  const [activeTab, setActiveTab] = useState<TabId>(initialTab);
  const [discPath, setDiscPath] = useState<string>("");
  const [discPathDraft, setDiscPathDraft] = useState<string>("");
  const [projectPath, setProjectPath] = useState<string>("");
  const [defaultProjectPath, setDefaultProjectPath] = useState<string>("./project.quark.json");
  const [statusMsg, setStatusMsg] = useState<string>("Ready");
  const [templatesOpen, setTemplatesOpen] = useState(false);
  const [templates, setTemplates] = useState<ProjectTemplateInfo[]>([]);
  const [importOpen, setImportOpen] = useState(false);
  const [importSource, setImportSource] = useState("");
  const [importTargetDir, setImportTargetDir] = useState("");
  const [importing, setImporting] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const [documentsDir, setDocumentsDir] = useState("");

  const handleOpenImportModal = () => {
    setImportError(null);
    if (!importTargetDir && documentsDir) {
      const sep = documentsDir.includes("\\") ? "\\" : "/";
      setImportTargetDir(`${documentsDir}${sep}QuarkDVD${sep}imported_disc`);
    }
    setImportOpen(true);
  };

  const handleRunImport = async () => {
    if (!importSource.trim() || !importTargetDir.trim()) {
      setImportError("Select both a source .ISO / VIDEO_TS folder and a destination project folder.");
      return;
    }
    setImporting(true);
    setImportError(null);
    setStatusMsg(`Importing ${importSource}…`);
    try {
      const res = await importDisc(importSource.trim(), importTargetDir.trim());
      setProjectPath(res.projectPath);
      replaceProject(res.project);
      setDiscPath(importSource.trim());
      setDiscPathDraft(importSource.trim());
      setImportOpen(false);
      setStatusMsg(
        `Imported ${res.menusImported} menu(s), ${res.titlesImported} title(s), ${res.assetsExtracted} asset(s) -> ${res.projectPath}`
      );
    } catch (e) {
      setImportError(String(e));
      setStatusMsg(`Import failed: ${String(e)}`);
    } finally {
      setImporting(false);
    }
  };

  const handleOpenTemplates = async () => {
    setTemplatesOpen(true);
    try {
      setTemplates(await listTemplates());
    } catch (e) {
      setStatusMsg(`Failed to list templates: ${String(e)}`);
    }
  };

  const handleSelectTemplate = async (tpl: ProjectTemplateInfo) => {
    setTemplatesOpen(false);
    try {
      const loaded = await loadTemplate(tpl.path);
      setProjectPath("");
      replaceProject(loaded);
      setStatusMsg(`Loaded template: ${tpl.name} (outputs set to Documents/QuarkDVD)`);
    } catch (e) {
      setStatusMsg(`Template load failed: ${String(e)}`);
    }
  };

  useEffect(() => {
    void getDefaultPaths()
      .then((paths) => {
        setDocumentsDir(paths.documentsDir);
        setDefaultProjectPath(paths.projectPath);
        updateProject((prev) => ({
          ...prev,
          settings: {
            ...prev.settings,
            outputDir: prev.settings.outputDir === "./authored-disc" ? paths.outputDir : prev.settings.outputDir,
            isoPath: prev.settings.isoPath === "./authored-disc.iso" ? paths.isoPath : prev.settings.isoPath,
          },
        }));
        markClean();
      })
      .catch(() => {});
  }, [updateProject, markClean]);

  const commitDiscPath = (next: string) => {
    const trimmed = next.trim();
    if (trimmed && trimmed !== discPath) {
      setDiscPath(trimmed);
      setStatusMsg(`Loaded disc source: ${trimmed}`);
    }
  };

  const browseCallback = (
    title: string,
    mode: "any" | "dir" | "file",
    initialPath: string,
    onPick: (path: string) => void
  ) => {
    const t = title.toLowerCase();
    const effectiveMode =
      mode === "file" && (t.includes("save") || t.includes("output")) ? "save" : mode;
    void pick({ title, mode: effectiveMode, initialPath }).then((picked) => {
      if (picked) onPick(picked);
    });
  };

  const handleNewProject = () => {
    replaceProject(structuredClone(DEFAULT_PROJECT));
    setProjectPath("");
    setStatusMsg("Created new DVD-Video project");
  };

  const handleSaveProjectAs = async () => {
    const picked = await pick({
      title: "Save Quark Project As (.quark.json)",
      mode: "save",
      initialPath: projectPath || defaultProjectPath,
      filters: [{ name: "Quark DVD Project", extensions: ["json"] }],
    });
    if (!picked) return;
    const target = picked.toLowerCase().endsWith(".json") ? picked : `${picked}.quark.json`;
    try {
      await saveProjectFile(target, project);
      setProjectPath(target);
      markClean();
      setStatusMsg(`Saved ${target}`);
    } catch (e) {
      setStatusMsg(`Save failed: ${String(e)}`);
    }
  };

  const handleSaveProject = async () => {
    if (!projectPath) {
      await handleSaveProjectAs();
      return;
    }
    try {
      await saveProjectFile(projectPath, project);
      markClean();
      setStatusMsg(`Saved ${projectPath}`);
    } catch (e) {
      setStatusMsg(`Save failed: ${String(e)}`);
    }
  };

  const handleOpenIso = () => {
    void pick({
      title: "Open DVD-Video .ISO Image",
      mode: "file",
      initialPath: discPath,
      filters: [{ name: "DVD-Video Disc Image", extensions: ["iso", "img"] }],
    }).then((picked) => {
      if (picked) {
        setDiscPathDraft(picked);
        setDiscPath(picked);
        setStatusMsg(`Loaded ISO image: ${picked}`);
      }
    });
  };

  const handleOpenVideoTsFolder = () => {
    void pick({
      title: "Select VIDEO_TS Folder",
      mode: "dir",
      initialPath: discPath,
    }).then((picked) => {
      if (picked) {
        setDiscPathDraft(picked);
        setDiscPath(picked);
        setStatusMsg(`Loaded VIDEO_TS folder: ${picked}`);
      }
    });
  };

  const handleLoadProject = async () => {
    const picked = await pick({
      title: "Open Quark Project (.quark.json)",
      mode: "file",
      initialPath: projectPath || defaultProjectPath,
      filters: [{ name: "Quark DVD Project", extensions: ["json"] }],
    });
    if (!picked) return;
    try {
      const loaded = await loadProjectFile(picked);
      setProjectPath(picked);
      replaceProject(loaded);
      setStatusMsg(`Loaded ${picked}`);
    } catch (e) {
      setStatusMsg(`Load failed: ${String(e)}`);
    }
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
          <button className="menu-btn" onClick={handleOpenTemplates}>
            Templates…
          </button>
          <button className="menu-btn" onClick={handleOpenImportModal}>
            Import Disc…
          </button>
          <button className="menu-btn" onClick={handleLoadProject}>
            Open…
          </button>
          <button className="menu-btn" onClick={handleSaveProject} title={projectPath || "Choose save location"}>
            Save{dirty ? " •" : ""}
          </button>
          <button className="menu-btn" onClick={handleSaveProjectAs}>
            Save As…
          </button>
          <button className="menu-btn" onClick={() => setActiveTab("timeline")}>
            Build Disc
          </button>
        </div>

        <div className="path-bar">
          <div className="path-pill">
            <span className="path-pill-label">Active Disc / ISO</span>
            <input
              value={discPathDraft}
              onChange={(e) => setDiscPathDraft(e.target.value)}
              onBlur={() => commitDiscPath(discPathDraft)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  commitDiscPath(discPathDraft);
                }
              }}
              placeholder="/path/to/VIDEO_TS or disc.iso"
            />
            <button
              className="secondary"
              style={{ padding: "3px 8px", fontSize: 11 }}
              title="Open a DVD-Video .ISO or .IMG disc image"
              onClick={handleOpenIso}
            >
              ISO…
            </button>
            <button
              className="secondary"
              style={{ padding: "3px 8px", fontSize: 11 }}
              title="Open a VIDEO_TS disc folder"
              onClick={handleOpenVideoTsFolder}
            >
              Folder…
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
              aria-current={activeTab === item.id ? "page" : undefined}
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
              aria-current={activeTab === item.id ? "page" : undefined}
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
          <div style={{ display: activeTab === "flow" ? "block" : "none" }}>
            <FlowGraphView
              discPath={discPath}
              project={project}
              onOpenIso={handleOpenIso}
              onOpenFolder={handleOpenVideoTsFolder}
              onOpenTemplates={handleOpenTemplates}
            />
          </div>
          <div style={{ display: activeTab === "assets" ? "block" : "none" }}>
            <AssetLibraryView
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
            />
          </div>
          <div style={{ display: activeTab === "encoder" ? "block" : "none" }}>
            <EncoderView
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
              onStatus={setStatusMsg}
            />
          </div>
          <div style={{ display: activeTab === "menu" ? "block" : "none" }}>
            <MenuDesignerView
              discPath={discPath}
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
            />
          </div>
          <div style={{ display: activeTab === "timeline" ? "block" : "none" }}>
            <TimelineView
              discPath={discPath}
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
              onOpenBuiltDisc={(path) => {
                setDiscPathDraft(path);
                setDiscPath(path);
                setActiveTab("verify");
                setStatusMsg(`Opened built disc: ${path}`);
              }}
            />
          </div>
          <div style={{ display: activeTab === "vm" ? "block" : "none" }}>
            <VmDebuggerView discPath={discPath} />
          </div>
          <div style={{ display: activeTab === "verify" ? "block" : "none" }}>
            <VerifierView discPath={discPath} />
          </div>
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

      {templatesOpen && (
        <Modal title="Project Templates" onClose={() => setTemplatesOpen(false)} width={620}>
          <div style={{ display: "grid", gap: 8 }}>
            {templates.length === 0 ? (
              <div style={{ color: "var(--muted)", fontSize: 12 }}>
                No bundled templates found.
              </div>
            ) : (
              templates.map((tpl) => (
                <button
                  key={tpl.id}
                  type="button"
                  className="inset-panel"
                  style={{
                    textAlign: "left",
                    cursor: "pointer",
                    display: "grid",
                    gap: 4,
                    color: "var(--text)",
                  }}
                  onClick={() => void handleSelectTemplate(tpl)}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                    <strong style={{ fontSize: 13 }}>{tpl.name}</strong>
                    <span className="badge ok">
                      {tpl.standard} · {tpl.aspect}
                    </span>
                  </div>
                  <div style={{ fontSize: 11.5, color: "var(--muted)", lineHeight: 1.4 }}>
                    {tpl.description}
                  </div>
                </button>
              ))
            )}
          </div>
        </Modal>
      )}

      {importOpen && (
        <Modal title="Import DVD-Video Disc into Project" onClose={() => !importing && setImportOpen(false)} width={640}>
          <div style={{ display: "grid", gap: 12 }}>
            <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
              Demuxes all MPEG-2 video (<code>.m2v</code>), audio (<code>.ac3</code>/<code>.dts</code>/<code>.mp2</code>),
              and subtitles (<code>.sup</code>) into a clean <code>assets/</code> folder, decompiles IFO VM scripts &amp;
              menu buttons, and saves an editable <code>project.quark.json</code>.
            </div>

            <div style={{ display: "grid", gap: 6 }}>
              <label style={{ fontSize: 11.5, color: "var(--text-dim)" }}>Source .ISO Image or VIDEO_TS Folder</label>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="mono"
                  style={{ flex: 1 }}
                  value={importSource}
                  onChange={(e) => setImportSource(e.target.value)}
                  placeholder="Select a .iso file or VIDEO_TS folder…"
                  disabled={importing}
                />
                <button
                  type="button"
                  className="secondary"
                  disabled={importing}
                  onClick={() =>
                    void pick({
                      title: "Select Source DVD-Video .ISO Image",
                      mode: "file",
                      initialPath: importSource,
                      filters: [{ name: "DVD-Video Disc Image", extensions: ["iso", "img"] }],
                    }).then((p) => p && setImportSource(p))
                  }
                >
                  ISO…
                </button>
                <button
                  type="button"
                  className="secondary"
                  disabled={importing}
                  onClick={() =>
                    void pick({
                      title: "Select Source VIDEO_TS Folder",
                      mode: "dir",
                      initialPath: importSource,
                    }).then((p) => p && setImportSource(p))
                  }
                >
                  Folder…
                </button>
              </div>
            </div>

            <div style={{ display: "grid", gap: 6 }}>
              <label style={{ fontSize: 11.5, color: "var(--text-dim)" }}>Destination Project Folder</label>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="mono"
                  style={{ flex: 1 }}
                  value={importTargetDir}
                  onChange={(e) => setImportTargetDir(e.target.value)}
                  placeholder="Destination folder for project.quark.json and assets/"
                  disabled={importing}
                />
                <button
                  type="button"
                  className="secondary"
                  disabled={importing}
                  onClick={() =>
                    void pick({
                      title: "Select Destination Project Folder",
                      mode: "dir",
                      initialPath: importTargetDir || documentsDir,
                    }).then((p) => p && setImportTargetDir(p))
                  }
                >
                  Browse…
                </button>
              </div>
            </div>

            <ErrorBanner message={importError} />

            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
              <button
                type="button"
                className="secondary"
                disabled={importing}
                onClick={() => setImportOpen(false)}
              >
                Cancel
              </button>
              <button
                type="button"
                className="primary"
                disabled={importing || !importSource.trim() || !importTargetDir.trim()}
                onClick={() => void handleRunImport()}
              >
                {importing ? "Importing & Demuxing…" : "Import Disc"}
              </button>
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
