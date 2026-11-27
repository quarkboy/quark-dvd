import { useEffect, useRef, useState } from "react";
import {
  DEFAULT_PROJECT,
  quark,
  type ProjectTitle,
  type NavGraphNode,
  type PreflightFinding,
  type QuarkProject,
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
import { ProjectOutline } from "./components/ProjectOutline";
import { SceneMenuDialog } from "./components/SceneMenuDialog";
import { useDiscBuild } from "./state/useDiscBuild";
import { BuildTestView } from "./views/BuildTestView";
import {
  analysisPath,
  currentBuild,
  recallBuild,
  rememberBuild,
  type RevisionCheck,
  type BuiltDisc,
  type ButtonSelection,
  type AnalysisTarget,
} from "./domain/buildTest";
import { AssetLibraryView } from "./views/AssetLibraryView";
import { SubpictureView } from "./views/SubpictureView";
import { AudioEncoderView } from "./views/AudioEncoderView";
import { EncoderView } from "./views/EncoderView";
import { FlowGraphView } from "./views/FlowGraphView";
import { MenuDesignerView } from "./views/MenuDesignerView";
import { ProjectSettingsView } from "./views/ProjectSettingsView";
import { TimelineView, type TitleSection } from "./views/TimelineView";
import { VmDebuggerView } from "./views/VmDebuggerView";
import { VerifierView } from "./views/VerifierView";

type TabId =
  | "project"
  | "flow"
  | "assets"
  | "encoder"
  | "audio-encoder"
  | "subpictures"
  | "menu"
  | "timeline"
  | "build"
  | "vm"
  | "verify";

interface NavDef {
  id: TabId;
  label: string;
  section: "Author" | "Analyze";
  icon: JSX.Element;
}

const NAV_ITEMS: NavDef[] = [
  {
    id: "project",
    label: "Project settings",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <path d="M4 6h9m4 0h3M4 12h3m4 0h9M4 18h10m4 0h2" />
        <circle cx="15" cy="6" r="2" />
        <circle cx="9" cy="12" r="2" />
        <circle cx="16" cy="18" r="2" />
      </svg>
    ),
  },
  {
    id: "flow",
    label: "Disc Flow",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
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
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
      </svg>
    ),
  },
  {
    id: "encoder",
    label: "MPEG-2 Encoder",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <rect x="2" y="4" width="20" height="16" rx="2" />
        <path d="M7 4v16M17 4v16M2 9h5M17 9h5M2 15h5M17 15h5" />
      </svg>
    ),
  },
  {
    id: "subpictures",
    label: "Subtitle preparation",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <rect x="2" y="4" width="20" height="16" rx="2" />
        <path d="M5 13h6m2 0h6M7 16h10" />
      </svg>
    ),
  },
  {
    id: "audio-encoder",
    label: "Audio Encoder",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        aria-hidden="true"
      >
        <path d="M3 10v4m4-8v12m5-16v20m5-16v12m4-8v4" />
      </svg>
    ),
  },
  {
    id: "menu",
    label: "Menu & SPU",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <rect x="3" y="4" width="18" height="16" rx="2" />
        <rect x="7" y="8" width="10" height="3" rx="1" />
        <rect x="7" y="13" width="10" height="3" rx="1" />
      </svg>
    ),
  },
  {
    id: "timeline",
    label: "Titles & Chapters",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <rect x="2" y="5" width="20" height="14" rx="2" />
        <path d="M2 10h20M7 5v14M17 5v14" />
      </svg>
    ),
  },
  {
    id: "build",
    label: "Build & Test",
    section: "Author",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
        <circle cx="11" cy="11" r="8" />
        <circle cx="11" cy="11" r="2" />
        <path d="m15 18 2 2 5-6" />
      </svg>
    ),
  },
  {
    id: "vm",
    label: "VM Debugger",
    section: "Analyze",
    icon: (
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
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
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
      >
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
    if (
      param &&
      [
        "project",
        "flow",
        "assets",
        "encoder",
        "audio-encoder",
        "subpictures",
        "menu",
        "timeline",
        "build",
        "vm",
        "verify",
      ].includes(param)
    ) {
      return param as TabId;
    }
    return "flow";
  })();
  const {
    project,
    dirty,
    undoLabel,
    undo,
    setProject,
    updateProject,
    replaceProject: replaceState,
    markClean,
  } = useProject();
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
  const [importTargetCustom, setImportTargetCustom] = useState(false);
  const [destination, setDestination] = useState<{
    path: string;
    occupied: boolean;
    projectPath: string | null;
  } | null>(null);
  const [importing, setImporting] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const [documentsDir, setDocumentsDir] = useState("");

  const [revisionCheck, setRevisionCheck] = useState<RevisionCheck | null>(null);
  const [built, setBuilt] = useState<BuiltDisc | null>(null);
  const [analysisTarget, setAnalysisTarget] = useState<AnalysisTarget>("reference");
  const [routeRequest, setRouteRequest] = useState(0);
  const [endTest, setEndTest] = useState<{ id: string } | null>(null);
  const [testButton, setTestButton] = useState<ButtonSelection | null>(null);
  const [editFinding, setEditFinding] = useState<PreflightFinding | null>(null);
  const qcPath = analysisPath(analysisTarget, discPath, built);
  const [projectEpoch, setProjectEpoch] = useState(0);
  const discBuild = useDiscBuild(projectPath, projectEpoch, setBuilt, setStatusMsg);
  const [titleSection, setTitleSection] = useState<TitleSection>("chapters");
  const [titleId, setTitleId] = useState("");
  const [menuEditRequest, setMenuEditRequest] = useState(0);
  const [menuSource, setMenuSource] = useState(`proj:${project.menus[0]?.id ?? ""}`);
  const [previewGop, setPreviewGop] = useState(0);
  const [replacement, setReplacement] = useState<(() => void) | null>(null);
  const subtitleGuard = useRef<((action: () => void) => void) | null>(null);
  const guardReplacement = (action: () => void) => {
    const proceed = () => {
      if (subtitleGuard.current) subtitleGuard.current(action);
      else action();
    };
    if (dirty) setReplacement(() => proceed);
    else proceed();
  };
  const latestProject = useRef(project);
  latestProject.current = project;
  const [flowLocation, setFlowLocation] = useState<NavGraphNode>();
  const [outlineOpen, setOutlineOpen] = useState(false);
  const [outlinePinned, setOutlinePinned] = useState(
    () => localStorage.getItem("studio.outline.pinned") === "true"
  );
  const [wide, setWide] = useState(() => window.matchMedia("(min-width: 1280px)").matches);
  useEffect(() => {
    const media = window.matchMedia("(min-width: 1280px)");
    const update = () => setWide(media.matches);
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  const pinOutline = (value: boolean) => {
    setOutlinePinned(value);
    localStorage.setItem("studio.outline.pinned", String(value));
  };
  const activeMenu = project.menus.find((m) => menuSource === "proj:" + m.id);
  const [sceneTitle, setSceneTitle] = useState<ProjectTitle | null>(null);
  const activeTitle = project.titles.find((t) => t.id === titleId) ?? project.titles[0];
  const selectTitle = (id: string) => {
    setTitleId(id);
    setPreviewGop(0);
  };
  const replaceProject = (next: QuarkProject, document = "") => {
    replaceState(next);
    setProjectEpoch((n) => n + 1);
    setTitleSection("chapters");
    selectTitle(next.titles[0]?.id ?? "");
    setMenuSource(`proj:${next.menus[0]?.id ?? ""}`);
    setDiscPath(next.meta.sourceDiscPath ?? "");
    setDiscPathDraft(next.meta.sourceDiscPath ?? "");
    setAnalysisTarget("reference");
    const previous = recallBuild(document);
    setBuilt(previous);
    setRevisionCheck(null);
    setRouteRequest(0);
    setEndTest(null);
    setTestButton(previous?.selection ?? null);
    setEditFinding(null);
    setSceneTitle(null);
  };

  useEffect(() => {
    if (!importOpen || !importTargetDir.trim()) return;
    let live = true;
    const path = importTargetDir.trim();
    const timer = window.setTimeout(() => {
      quark
        .importDestination(path)
        .then((info) => {
          if (live) setDestination({ path, ...info });
        })
        .catch(() => {
          if (live) setDestination(null);
        });
    }, 160);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [importOpen, importTargetDir]);
  const destinationHere = destination?.path === importTargetDir.trim() ? destination : null;
  const changeImportSource = (path: string) => {
    setImportSource(path);
    setImportError(null);
    if (importTargetCustom || !documentsDir) return;
    const pieces = path.trim().split(/[\\/]/).filter(Boolean);
    if (pieces.at(-1)?.toUpperCase() === "VIDEO_TS") pieces.pop();
    const slug =
      (pieces.at(-1) || "Imported disc").replace(/\.(iso|img)$/i, "").replace(/[<>:"|?*]/g, "_") ||
      "Imported disc";
    const sep = documentsDir.includes("\\") ? "\\" : "/";
    setImportTargetDir([documentsDir, "QuarkDVD", slug].join(sep));
  };
  const handleOpenImportModal = () => {
    setImportError(null);
    setDestination(null);
    setImportTargetCustom(false);
    setImportTargetDir("");
    setImportSource("");
    setImportOpen(true);
  };
  async function openExistingImport(path: string) {
    try {
      const existing = await loadProjectFile(path);
      replaceProject(existing, path);
      setProjectPath(path);
      setImportOpen(false);
      setActiveTab("flow");
      setStatusMsg(`Opened ${path}`);
    } catch (err) {
      setImportError(String(err));
    }
  }

  const handleRunImport = async () => {
    if (!importSource.trim() || !importTargetDir.trim()) {
      setImportError(
        "Select both a source .ISO / VIDEO_TS folder and a destination project folder."
      );
      return;
    }
    setImporting(true);
    setImportError(null);
    setStatusMsg(`Importing ${importSource}…`);
    try {
      const res = await importDisc(importSource.trim(), importTargetDir.trim());
      setProjectPath(res.projectPath);
      replaceProject(res.project, res.projectPath);
      setDiscPath(importSource.trim());
      setDiscPathDraft(importSource.trim());
      setImportOpen(false);
      setActiveTab("flow");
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
        updateProject(
          (prev) => ({
            ...prev,
            settings: {
              ...prev.settings,
              outputDir:
                prev.settings.outputDir === "./authored-disc"
                  ? paths.outputDir
                  : prev.settings.outputDir,
              isoPath:
                prev.settings.isoPath === "./authored-disc.iso"
                  ? paths.isoPath
                  : prev.settings.isoPath,
            },
          }),
          true
        );
      })
      .catch(() => {});
  }, [updateProject]);

  const commitDiscPath = (next: string) => {
    const trimmed = next.trim();
    if (trimmed !== discPath) {
      setDiscPath(trimmed);
      setStatusMsg(trimmed ? `Loaded reference disc: ${trimmed}` : "Reference cleared");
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
      if (built) rememberBuild(target, built);
      markClean(project);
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
      markClean(project);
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
      replaceProject(loaded, picked);
      setStatusMsg(`Loaded ${picked}`);
    } catch (e) {
      setStatusMsg(`Load failed: ${String(e)}`);
    }
  };

  const openFinding = (finding: PreflightFinding) => {
    setEditFinding({ ...finding });
    if (finding.object === "title") {
      selectTitle(finding.id);
      setTitleSection(["audio", "subtitle"].includes(finding.field) ? "tracks" : "settings");
      setActiveTab("timeline");
    } else if (finding.object === "menu") {
      setMenuSource(`proj:${finding.id}`);
      setMenuEditRequest((n) => n + 1);
      setActiveTab("menu");
    }
  };
  return (
    <div className="studio-shell">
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
          <span>QUARK DVD STUDIO</span>
        </div>

        <div className="topbar-divider" />

        <div className="menu-actions">
          <button className="menu-btn" onClick={() => guardReplacement(handleNewProject)}>
            New
          </button>
          <button className="menu-btn" onClick={() => guardReplacement(handleOpenTemplates)}>
            Templates…
          </button>
          <button className="menu-btn" onClick={() => guardReplacement(handleOpenImportModal)}>
            Import Disc…
          </button>
          <button className="menu-btn" onClick={() => guardReplacement(handleLoadProject)}>
            Open…
          </button>
          <button
            className="menu-btn"
            onClick={handleSaveProject}
            title={projectPath || "Choose save location"}
          >
            Save{dirty ? " •" : ""}
          </button>
          <button className="menu-btn" disabled={!undoLabel} onClick={undo}>
            {undoLabel ? `Undo ${undoLabel}` : "Undo"}
          </button>
          <button className="menu-btn" onClick={handleSaveProjectAs}>
            Save As…
          </button>
          <button className="menu-btn" onClick={() => setActiveTab("build")}>
            Build…
          </button>
        </div>

        <div className="path-bar">
          <div className="path-pill">
            <span className="path-pill-label">Reference disc</span>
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

      <div className={"studio-body" + (wide && outlinePinned ? " has-outline" : "")}>
        <aside className="sidebar">
          <button
            className="nav-item outline-trigger"
            title="Project outline"
            onClick={() => {
              if (wide && outlinePinned)
                document.querySelector<HTMLInputElement>(".outline-dock input")?.focus();
              else setOutlineOpen(true);
            }}
          >
            <svg
              aria-hidden="true"
              width="16"
              height="16"
              viewBox="0 0 16 16"
              fill="none"
              stroke="currentColor"
            >
              <path d="M2 2h5v3H2zM4 5v8h4M4 8h4M8 7h6v2H8zM8 12h6v2H8z" />
            </svg>
            <span>Project outline</span>
          </button>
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
            <div
              style={{
                color: "var(--text)",
                fontWeight: 600,
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {project.meta.name}
            </div>
            <div>
              {project.settings.standard} · {project.settings.aspect} ·{" "}
              {project.settings.targetMedia}
            </div>
            <div>
              {project.menus.length} menu(s) · {project.titles.length} title(s) ·{" "}
              {project.assets.length} asset(s)
            </div>
          </div>
        </aside>

        <ProjectOutline
          key={projectEpoch + "-outline"}
          project={project}
          wide={wide}
          pinned={outlinePinned}
          open={outlineOpen}
          onPin={pinOutline}
          current={
            activeTab === "flow" && flowLocation?.projectId
              ? (flowLocation.domain === "VTST" ? "Title:" : "Menu:") + flowLocation.projectId
              : activeTab === "timeline" && activeTitle
                ? "Title:" + activeTitle.id
                : activeTab === "menu" && activeMenu
                  ? "Menu:" + activeMenu.id
                  : undefined
          }
          onClose={() => setOutlineOpen(false)}
          onTitle={(id) => {
            setEditFinding(null);
            selectTitle(id);
            setTitleSection("chapters");
            setActiveTab("timeline");
            setOutlineOpen(false);
          }}
          onMenu={(id) => {
            setEditFinding(null);
            setMenuSource("proj:" + id);
            setMenuEditRequest((n) => n + 1);
            setActiveTab("menu");
            setOutlineOpen(false);
          }}
        />
        <main className="workspace" key={projectEpoch}>
          {!wide && (
            <nav className="compact-crumb" aria-label="Current location">
              <button onClick={() => setOutlineOpen(true)}>{project.meta.name}</button>
              <span>› {NAV_ITEMS.find((item) => item.id === activeTab)?.label}</span>
              {activeTab === "timeline" && activeTitle && <strong>› {activeTitle.name}</strong>}
              {activeTab === "flow" && flowLocation && (
                <strong>
                  › {flowLocation.domain === "FP" ? "First play" : flowLocation.label}
                </strong>
              )}
              {activeTab === "menu" && (
                <strong>› {activeMenu?.name ?? "Reference disc menu"}</strong>
              )}
            </nav>
          )}
          {activeTab === "project" && (
            <ProjectSettingsView
              project={project}
              discPath={discPath}
              onChangeProject={setProject}
            />
          )}
          <div style={{ display: activeTab === "flow" ? "block" : "none" }}>
            <FlowGraphView
              onLocation={setFlowLocation}
              visible={activeTab === "flow"}
              onTestRoute={() => {
                setActiveTab("build");
                setRouteRequest((n) => n + 1);
              }}
              onChange={setProject}
              onTestEnd={(id) => {
                setEndTest({ id });
                setActiveTab("build");
              }}
              discPath={discPath}
              project={project}
              onOpenIso={handleOpenIso}
              onOpenFolder={handleOpenVideoTsFolder}
              onOpenTemplates={() => guardReplacement(handleOpenTemplates)}
            />
          </div>
          <div style={{ display: activeTab === "assets" ? "block" : "none" }}>
            <AssetLibraryView
              visible={activeTab === "assets"}
              titleId={activeTitle?.id}
              menuId={menuSource.startsWith("proj:") ? menuSource.slice(5) : undefined}
              onTitle={selectTitle}
              onCreated={(id) => {
                selectTitle(id);
                setTitleSection("chapters");
                setActiveTab("timeline");
              }}
              onMenu={(id) => setMenuSource(`proj:${id}`)}
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
            />
          </div>
          <div hidden={activeTab !== "subpictures"}>
            <SubpictureView
              guard={subtitleGuard}
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
            />
          </div>
          <div hidden={activeTab !== "audio-encoder"}>
            <AudioEncoderView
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
              editFinding={editFinding}
              onTestButton={(menuId, buttonId) => {
                setEndTest(null);
                setTestButton({ menuId, buttonId });
                setActiveTab("build");
              }}
              visible={activeTab === "menu"}
              editRequest={menuEditRequest}
              sourceId={menuSource}
              setSourceId={setMenuSource}
              selectedTitleId={activeTitle?.id}
              onOpenChapter={(id, gop) => {
                selectTitle(id);
                setTitleSection("chapters");
                setPreviewGop(gop);
                setActiveTab("timeline");
              }}
              discPath={discPath}
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
            />
          </div>
          <div style={{ display: activeTab === "timeline" ? "block" : "none" }}>
            <TimelineView
              onTestEnd={(id) => {
                setEndTest({ id });
                setActiveTab("build");
              }}
              visible={activeTab === "timeline"}
              section={titleSection}
              setSection={setTitleSection}
              editFinding={editFinding}
              selectedTitleId={activeTitle?.id ?? ""}
              setSelectedTitleId={selectTitle}
              previewGop={previewGop}
              setPreviewGop={setPreviewGop}
              onSceneMenu={setSceneTitle}
              project={project}
              onChangeProject={setProject}
              onBrowse={browseCallback}
            />
          </div>
          <div style={{ display: activeTab === "build" ? "block" : "none" }}>
            <BuildTestView
              routeRequest={routeRequest}
              visible={["build", "vm", "verify"].includes(activeTab)}
              project={project}
              document={projectPath}
              reference={discPath}
              built={built}
              revisionCheck={revisionCheck}
              onRevision={setRevisionCheck}
              endTest={endTest}
              onEndTest={setEndTest}
              discBuild={discBuild}
              selection={testButton}
              onSelect={setTestButton}
              onChange={setProject}
              onEdit={openFinding}
              onBrowse={browseCallback}
              onAnalyze={(tool, target) => {
                setAnalysisTarget(target);
                setActiveTab(tool);
              }}
            />
          </div>
          {(activeTab === "vm" || activeTab === "verify") && (
            <div className="analysis-source card">
              <label>
                Inspect disc{" "}
                <select
                  value={analysisTarget}
                  onChange={(e) => setAnalysisTarget(e.target.value as AnalysisTarget)}
                >
                  <option value="reference">Reference disc</option>
                  {built?.report.isoPath && <option value="iso">Last built ISO</option>}
                  {built && <option value="folder">Last built VIDEO_TS</option>}
                </select>
              </label>
              <code>{qcPath || "Choose a reference disc or build the project."}</code>
              {analysisTarget !== "reference" && !currentBuild(project, built, revisionCheck) && (
                <span className="build-stale">Earlier project revision</span>
              )}
            </div>
          )}
          <div style={{ display: activeTab === "vm" ? "block" : "none" }}>
            <VmDebuggerView
              key={`${qcPath}-${analysisTarget === "reference" ? 0 : built?.completed}`}
              discPath={qcPath}
            />
          </div>
          <div style={{ display: activeTab === "verify" ? "block" : "none" }}>
            <VerifierView
              key={`${qcPath}-${analysisTarget === "reference" ? 0 : built?.completed}`}
              discPath={qcPath}
            />
          </div>
        </main>
      </div>

      {replacement && (
        <Modal title="Unsaved project changes" onClose={() => setReplacement(null)}>
          <p>Replacing “{project.meta.name}” will discard its unsaved edits.</p>
          <div className="scene-actions">
            <button autoFocus onClick={() => setReplacement(null)}>
              Keep editing
            </button>
            <button
              onClick={() => {
                setReplacement(null);
                replacement();
              }}
            >
              Continue without saving
            </button>
          </div>
        </Modal>
      )}
      {sceneTitle && (
        <SceneMenuDialog
          project={project}
          title={sceneTitle}
          onClose={() => setSceneTitle(null)}
          onCreate={(updated, id) => {
            if (latestProject.current !== project)
              throw new Error(
                "The project changed during generation. Reopen this dialog and choose the destination again."
              );
            setProject(updated);
            setMenuSource(`proj:${id}`);
            setEditFinding(null);
            setSceneTitle(null);
            setMenuEditRequest((n) => n + 1);
            setActiveTab("menu");
            setStatusMsg("Scene pages created and linked to the parent menu.");
          }}
        />
      )}
      <footer className="statusbar">
        <div className="statusbar-group">
          <span>
            <span className="status-dot" />
            {discBuild.active
              ? `${discBuild.active.projectName} · ${discBuild.active.progress.cancelled ? "Cancelling build…" : discBuild.active.progress.stage}`
              : statusMsg}
          </span>
          {discBuild.active && activeTab !== "build" && (
            <button onClick={() => setActiveTab("build")}>View build</button>
          )}
        </div>
        <div className="statusbar-group">
          <span>VOL: {project.settings.volumeId}</span>
          <span>
            {project.settings.standard} {project.settings.aspect}
          </span>
          <span>DVD-Video Spec 1.1</span>
        </div>
      </footer>

      {templatesOpen && (
        <Modal title="Project Templates" onClose={() => setTemplatesOpen(false)} width={620}>
          <div style={{ display: "grid", gap: 8 }}>
            {templates.length === 0 ? (
              <div style={{ color: "var(--muted)", fontSize: 12 }}>No bundled templates found.</div>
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
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      gap: 8,
                    }}
                  >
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
        <Modal
          title="Import DVD-Video Disc into Project"
          onClose={() => !importing && setImportOpen(false)}
          width={640}
        >
          <div style={{ display: "grid", gap: 12 }}>
            <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
              Demuxes all MPEG-2 video (<code>.m2v</code>), audio (<code>.ac3</code>/
              <code>.dts</code>/<code>.mp2</code>), and subtitles (<code>.sup</code>) into a clean{" "}
              <code>assets/</code> folder, decompiles IFO VM scripts &amp; menu buttons, and saves
              an editable <code>project.quark.json</code>.
            </div>

            <div style={{ display: "grid", gap: 6 }}>
              <label style={{ fontSize: 11.5, color: "var(--text-dim)" }}>
                Source .ISO Image or VIDEO_TS Folder
              </label>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="mono"
                  style={{ flex: 1 }}
                  value={importSource}
                  onChange={(e) => changeImportSource(e.target.value)}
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
                    }).then((p) => p && changeImportSource(p))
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
                    }).then((p) => p && changeImportSource(p))
                  }
                >
                  Folder…
                </button>
              </div>
            </div>

            <div style={{ display: "grid", gap: 6 }}>
              <label style={{ fontSize: 11.5, color: "var(--text-dim)" }}>
                Destination Project Folder
              </label>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="mono"
                  style={{ flex: 1 }}
                  value={importTargetDir}
                  onChange={(e) => {
                    setImportTargetCustom(true);
                    setImportTargetDir(e.target.value);
                    setImportError(null);
                  }}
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
                    }).then((p) => {
                      if (p) {
                        setImportTargetCustom(true);
                        setImportTargetDir(p);
                        setImportError(null);
                      }
                    })
                  }
                >
                  Browse…
                </button>
              </div>
            </div>

            {destinationHere?.occupied && (
              <div className="inset-panel" role="status">
                <p>
                  This folder already contains a project or import assets. Choose a new folder for a
                  fresh import.
                </p>
                {destinationHere.projectPath && (
                  <button onClick={() => void openExistingImport(destinationHere.projectPath!)}>
                    Open existing project
                  </button>
                )}
              </div>
            )}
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
                disabled={
                  importing ||
                  destinationHere?.occupied ||
                  !importSource.trim() ||
                  !importTargetDir.trim()
                }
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
